use super::lineage::HistorySegment;
use crate::store::*;
use hanafubuki_agent_kernel::trajectory::{
    records::{Previous, Record, RecordPage, Window},
    TrajectoryPageRequest,
};
use std::ops::Range;

impl FileAgentHistoryStore {
    pub(in crate::store) fn record_page(
        &self,
        request: &TrajectoryPageRequest,
        local_only: bool,
    ) -> Result<RecordPage, AgentHistoryStoreError> {
        let id = request.history.session_id;
        let head = self.load_head_revision_inner(id)?;
        let revision = request.history.through_revision.unwrap_or(head);
        if revision.value() > head.value() {
            return Err(AgentHistoryStoreError::InvalidCursor(
                "trajectory revision is newer than the session".into(),
            ));
        }
        let mut connection = self.connection()?;
        let db = connection.transaction().map_err(database_error)?;
        let mut lineage = self.resolve_lineage(id, &db)?;
        if local_only {
            lineage.retain(|s| s.session_id == id);
        }
        for segment in &lineage {
            if let Some(error) = self.inner.projection_lag.lock().get(&segment.session_id) {
                return Err(AgentHistoryStoreError::ProjectionUnavailable(
                    error.reason().to_string(),
                ));
            }
        }
        let end: i64 = db
            .query_row(
                "SELECT COALESCE(MAX(record_ordinal) + 1, 0) FROM agent_history_records
             WHERE session_id = ? AND session_revision <= ?",
                params![
                    to_i64(id.value(), "session id")?,
                    to_i64(revision.value(), "trajectory revision")?
                ],
                |row| row.get(0),
            )
            .map_err(database_error)?;
        let end = from_i64(end, "trajectory end")?;
        let segments = lineage
            .iter()
            .map(|s| (s.session_id, s.end_record_ordinal_exclusive.unwrap_or(end)))
            .collect();
        let Window { ranges, mut page } = Window::new(request, revision, segments)?;
        for (source, range) in ranges {
            let upper = if source == id {
                page.end
            } else {
                lineage
                    .iter()
                    .find(|s| s.session_id == source)
                    .and_then(|s| s.end_record_ordinal_exclusive)
                    .ok_or_else(|| {
                        AgentHistoryStoreError::InvalidCursor("hidden history source".into())
                    })?
            };
            let segment = HistorySegment {
                session_id: source,
                end_record_ordinal_exclusive: Some(upper),
            };
            self.read_records(&db, &segment, range, &mut page.records)?;
        }
        Ok(page)
    }

    fn read_records(
        &self,
        db: &Connection,
        segment: &HistorySegment,
        range: Range<u64>,
        records: &mut Vec<Record>,
    ) -> Result<(), AgentHistoryStoreError> {
        let source = segment.session_id;
        let source_id = to_i64(source.value(), "session id")?;
        let path: String = db
            .query_row(
                "SELECT rollout_path FROM agent_sessions WHERE session_id = ?",
                [source_id],
                |r| r.get(0),
            )
            .map_err(database_error)?;
        ensure_scoped_path(Path::new(&path), &self.inner.paths.root)?;
        let mut file = BufReader::new(File::open(path).map_err(io_error)?);
        let mut buffer = Vec::new();
        let mut previous = Previous::default();
        // Only the preceding checkpoint is needed to distinguish carried
        // usage and terminal snapshots from new responses and completions.
        let mut prior = db.prepare_cached(
            "SELECT record_ordinal, start_byte_offset, end_byte_offset FROM agent_history_records
             WHERE session_id = ? AND record_ordinal < ? ORDER BY record_ordinal DESC"
        ).map_err(database_error)?;
        let mut rows = prior
            .query(params![source_id, to_i64(range.start, "first record")?])
            .map_err(database_error)?;
        while let Some(row) = rows.next().map_err(database_error)? {
            if let Some(state) = read_record(row, source, &mut file, &mut buffer)?
                .payload
                .runtime_checkpoint
            {
                previous = Previous::from_checkpoint(&state);
                break;
            }
        }
        let mut offsets = db.prepare_cached(
            "SELECT record_ordinal, start_byte_offset, end_byte_offset FROM agent_history_records
             WHERE session_id = ? AND record_ordinal >= ? AND record_ordinal < ? ORDER BY record_ordinal"
        ).map_err(database_error)?;
        let mut rows = offsets
            .query(params![
                source_id,
                to_i64(range.start, "first record")?,
                to_i64(range.end, "end record")?
            ])
            .map_err(database_error)?;
        for ordinal in range {
            let row = rows
                .next()
                .map_err(database_error)?
                .ok_or_else(missing_record)?;
            let record = read_record(row, source, &mut file, &mut buffer)?;
            if record.ordinal != ordinal {
                return Err(missing_record());
            }
            let payload = record.payload;
            let header = payload
                .runtime_checkpoint
                .as_ref()
                .map(|state| previous.observe(state, &payload.history_mutations))
                .unwrap_or_default();
            let mut items = Vec::new();
            for mutation in payload.history_mutations {
                let AgentHistoryMutation::AppendItem { mut item } = mutation else {
                    continue;
                };
                item.source_session_id = source;
                if matches!(
                    item.content,
                    ConversationItem::CompactionSummary { .. }
                        | ConversationItem::AssistantMessage { .. }
                ) {
                    let order = db.prepare_cached("SELECT first_item_order FROM agent_history_items WHERE session_id=? AND item_id=?")
                        .map_err(database_error)?.query_row(params![source_id, to_i64(item.item_id.value(),"item id")?], |r|r.get(0)).map_err(database_error)?;
                    self.restore_turn_completion(db, segment, None, order, &mut item)?;
                }
                items.push(item);
            }
            records.push(Record {
                source,
                ordinal,
                header,
                measurements: payload.measurements,
                items,
            });
        }
        Ok(())
    }
}

fn missing_record() -> AgentHistoryStoreError {
    AgentHistoryStoreError::ProjectionUnavailable("missing or stale history record offset".into())
}

fn read_record(
    row: &rusqlite::Row<'_>,
    source: AgentSessionId,
    file: &mut BufReader<File>,
    buffer: &mut Vec<u8>,
) -> Result<AgentHistoryRecord, AgentHistoryStoreError> {
    let ordinal = from_i64(row.get(0).map_err(database_error)?, "ordinal")?;
    let start = from_i64(row.get(1).map_err(database_error)?, "start byte")?;
    let end = from_i64(row.get(2).map_err(database_error)?, "end byte")?;
    if file.stream_position().map_err(io_error)? != start {
        file.seek(SeekFrom::Start(start)).map_err(io_error)?;
    }
    buffer.clear();
    let bytes = file.read_until(b'\n', buffer).map_err(io_error)?;
    if start.checked_add(bytes as u64) != Some(end) {
        return Err(missing_record());
    }
    let record = jsonl::decode_record(buffer)?;
    jsonl::validate_record(source, ordinal, &record)?;
    Ok(record)
}
