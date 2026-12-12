use super::*;
use crate::trajectory::{
    records::{Record, RecordPage, Window},
    TrajectoryPageRequest,
};

pub(super) struct Frame {
    pub(super) revision: AgentRevision,
    pub(super) measurements: Vec<crate::trajectory::Measurement>,
    pub(super) header: Header,
    pub(super) items: std::ops::Range<usize>,
}

impl Frame {
    pub(super) fn commit(
        commit: &AgentConversationCommit,
        first: usize,
        mut previous: Previous,
    ) -> Self {
        Self {
            revision: commit.runtime.revision,
            measurements: commit.measurements.clone(),
            header: previous.observe(&commit.runtime, &commit.history_mutations),
            items: first..first,
        }
    }
}

impl EphemeralAgentHistoryStore {
    pub(super) fn record_page(
        &self,
        request: &TrajectoryPageRequest,
    ) -> Result<RecordPage, AgentHistoryStoreError> {
        let source = request.history.session_id;
        let sessions = self.sessions.lock();
        let session = sessions
            .get(&source)
            .ok_or(AgentHistoryStoreError::NotFound { session_id: source })?;
        let frames = self.frames.lock();
        let frames = frames.get(&source).map(Vec::as_slice).unwrap_or_default();
        let head = frames
            .last()
            .map_or(session.runtime.revision, |f| f.revision);
        let revision = request.history.through_revision.unwrap_or(head);
        if revision.value() > head.value() {
            return Err(AgentHistoryStoreError::InvalidCursor(
                "trajectory revision is newer than the session".into(),
            ));
        }
        let end = frames.partition_point(|f| f.revision.value() <= revision.value());
        let Window { ranges, mut page } =
            Window::new(request, revision, vec![(source, end as u64)])?;
        for (_, range) in ranges {
            for ordinal in range {
                let frame = &frames[ordinal as usize];
                page.records.push(Record {
                    source,
                    ordinal,
                    header: frame.header.clone(),
                    measurements: frame.measurements.clone(),
                    items: session.model_context[frame.items.clone()].to_vec(),
                });
            }
        }
        Ok(page)
    }
}
