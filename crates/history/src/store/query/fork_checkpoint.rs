use crate::store::*;

// Follow the frozen parent prefix, including when the parent inherited the same window.
impl FileAgentHistoryStore {
    pub(in crate::store) fn inherited_checkpoint_revision(
        &self,
        child: AgentSessionId,
        mut base: AgentHistoryBase,
        boundary: &AgentModelContextBoundary,
    ) -> Result<Option<AgentRevision>, AgentHistoryStoreError> {
        let mut seen = HashSet::from([child]);
        while seen.insert(base.session_id) {
            let parent = self.runtime_at_cutoff(base)?;
            if &parent.model_context_boundary != boundary {
                return Ok(None);
            }
            if let Some(ancestor) = parent.history_base {
                if parent.compaction.is_none()
                    || matches!(boundary, AgentModelContextBoundary::Compacted { checkpoint }
                    if checkpoint.snapshot.source_revision.value() > parent.revision.value())
                {
                    base = ancestor;
                    continue;
                }
            }
            return Ok(Some(parent.revision));
        }
        Err(AgentHistoryStoreError::CorruptHistory(
            "cycle in fork checkpoint lineage".into(),
        ))
    }

    fn runtime_at_cutoff(
        &self,
        base: AgentHistoryBase,
    ) -> Result<hanafubuki_agent_kernel::PersistedAgentRuntimeState, AgentHistoryStoreError> {
        let path =
            self.lookup_rollout_path(base.session_id)?
                .ok_or(AgentHistoryStoreError::NotFound {
                    session_id: base.session_id,
                })?;
        ensure_scoped_path(&path, &self.inner.paths.root)?;
        let mut file = BufReader::new(File::open(path).map_err(io_error)?);
        let connection = self.connection()?;
        let mut offsets = connection.prepare("SELECT record_ordinal, start_byte_offset, end_byte_offset FROM agent_history_records WHERE session_id = ? AND record_ordinal < ? ORDER BY record_ordinal DESC").map_err(database_error)?;
        let mut rows = offsets
            .query(params![
                to_i64(base.session_id.value(), "session id")?,
                to_i64(base.end_ordinal_exclusive, "fork ordinal")?
            ])
            .map_err(database_error)?;
        let mut ordinal = base.end_ordinal_exclusive;
        let mut end = base.end_byte_offset;
        let mut bytes = Vec::new();
        while let Some(row) = rows.next().map_err(database_error)? {
            let (idx, start, stop): (u64, u64, u64) = (
                from_i64(row.get(0).map_err(database_error)?, "ordinal")?,
                from_i64(row.get(1).map_err(database_error)?, "start byte")?,
                from_i64(row.get(2).map_err(database_error)?, "end byte")?,
            );
            if idx.checked_add(1) != Some(ordinal) || stop != end || start >= stop {
                break;
            }
            file.seek(SeekFrom::Start(start)).map_err(io_error)?;
            bytes.clear();
            if file.read_until(b'\n', &mut bytes).map_err(io_error)? as u64 != stop - start {
                break;
            }
            let record = jsonl::decode_record(&bytes)?;
            jsonl::validate_record(base.session_id, idx, &record)?;
            if let Some(runtime) = record.payload.runtime_checkpoint {
                return Ok(runtime);
            }
            ordinal = idx;
            end = start;
        }
        Err(AgentHistoryStoreError::CorruptHistory(
            "no runtime checkpoint at the fork cutoff".into(),
        ))
    }
}
