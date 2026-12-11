//! Older rollouts kept completion metadata on the turn checkpoint alone.
use super::lineage::HistorySegment;
use crate::store::*;

impl FileAgentHistoryStore {
    pub(super) fn restore_turn_completion(
        &self,
        connection: &Connection,
        segment: &HistorySegment,
        revision: Option<AgentRevision>,
        item_order: i64,
        item: &mut AgentHistoryItem,
    ) -> Result<(), AgentHistoryStoreError> {
        let Some(turn_id) = item.turn_id else {
            return Ok(());
        };
        if matches!(item.content, ConversationItem::CompactionSummary { .. }) {
            // An older standalone /compact inherited the previous turn. Its
            // final answer can lie on another page of the same physical session.
            const AFTER_ANSWER: &str = "SELECT EXISTS (
                SELECT 1 FROM agent_turns t JOIN agent_history_items a
                  ON a.session_id = t.session_id AND a.turn_id = t.turn_id
                WHERE t.session_id = ?1 AND t.turn_id = ?2 AND t.status = 'completed'
                  AND a.first_item_order < ?3 AND a.item_type = 'assistant_message'
                  AND json_extract(a.item_json, '$.content.messageId') = t.final_answer_item_id)";
            let after_answer: bool = connection
                .prepare_cached(AFTER_ANSWER)
                .map_err(database_error)?
                .query_row(
                    params![
                        to_i64(segment.session_id.value(), "session id")?,
                        to_i64(turn_id.value(), "turn id")?,
                        item_order
                    ],
                    |row| row.get(0),
                )
                .map_err(database_error)?;
            if after_answer {
                item.turn_id = None;
            }
            return Ok(());
        }
        let ConversationItem::AssistantMessage { message_id, .. } = &item.content else {
            return Ok(());
        };
        if item.turn_final_answer_message_id == Some(*message_id)
            && item.timing.turn_completed_at_millis.is_some()
        {
            return Ok(());
        }
        let mut lookup = connection.prepare_cached(
            "SELECT s.rollout_path, r.start_byte_offset FROM agent_turns t
             JOIN agent_history_records r ON r.session_id = t.session_id AND r.record_ordinal = t.last_record_ordinal
             JOIN agent_sessions s ON s.session_id = t.session_id
             WHERE t.session_id = ?1 AND t.turn_id = ?2 AND t.final_answer_item_id = ?3 AND t.status = 'completed'
               AND (?4 IS NULL OR r.record_ordinal < ?4) AND (?5 IS NULL OR r.session_revision <= ?5)"
        ).map_err(database_error)?;
        let checkpoint = lookup
            .query_row(
                params![
                    to_i64(segment.session_id.value(), "session id")?,
                    to_i64(turn_id.value(), "turn id")?,
                    to_i64(message_id.value(), "message id")?,
                    segment
                        .end_record_ordinal_exclusive
                        .map(|v| to_i64(v, "fork ordinal"))
                        .transpose()?,
                    revision
                        .map(|r| to_i64(r.value(), "session revision"))
                        .transpose()?
                ],
                |row| {
                    Ok((
                        PathBuf::from(row.get::<_, String>(0)?),
                        row.get::<_, i64>(1)?,
                    ))
                },
            )
            .optional()
            .map_err(database_error)?;
        if let Some((path, offset)) = checkpoint {
            item.turn_final_answer_message_id = Some(*message_id);
            let offset = from_i64(offset, "record offset")?;
            let Ok(record) = self.read_indexed_record(&path, offset) else {
                // A missing optional timing record must not hide the indexed answer.
                return Ok(());
            };
            if let Some(turn) = record
                .payload
                .runtime_checkpoint
                .and_then(|runtime| runtime.turn)
            {
                item.timing = turn.completion_timing();
            }
        }
        Ok(())
    }

    pub(super) fn read_indexed_record(
        &self,
        path: &Path,
        offset: u64,
    ) -> Result<AgentHistoryRecord, AgentHistoryStoreError> {
        ensure_scoped_path(path, &self.inner.paths.root)?;
        let mut file = File::open(path).map_err(io_error)?;
        file.seek(SeekFrom::Start(offset)).map_err(io_error)?;
        let mut line = Vec::new();
        BufReader::new(file)
            .read_until(b'\n', &mut line)
            .map_err(io_error)?;
        jsonl::decode_record(&line)
    }
}
