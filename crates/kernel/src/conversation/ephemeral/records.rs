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
    pub(super) replaced: Vec<Replaced>,
}

/// Restore the few mutable fields of an item for a caller holding a
/// previous page boundary. Settling timing need not retain a second copy
/// of a long assistant reply or tool result.
pub(super) struct Replaced {
    index: usize,
    revision: u64,
    timing: hanafubuki_agent_session_types::AgentTurnTiming,
    answer: Option<crate::AgentMessageId>,
    content: Option<Box<ConversationItem>>,
}
impl Replaced {
    pub(super) fn new(index: usize, old: AgentHistoryItem, now: &AgentHistoryItem) -> Self {
        Self {
            index,
            revision: old.item_revision,
            timing: old.timing,
            answer: old.turn_final_answer_message_id,
            content: (old.content != now.content).then(|| Box::new(old.content)),
        }
    }
    fn restore(&self, item: &mut AgentHistoryItem) {
        item.item_revision = self.revision;
        item.timing = self.timing;
        item.turn_final_answer_message_id = self.answer;
        if let Some(content) = &self.content {
            item.content.clone_from(content);
        }
    }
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
            replaced: Vec::new(),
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
                let mut items = session.model_context[frame.items.clone()].to_vec();
                for later in frames[page.end as usize..].iter().rev() {
                    for prior in later.replaced.iter().rev() {
                        if frame.items.contains(&prior.index) {
                            prior.restore(&mut items[prior.index - frame.items.start]);
                        }
                    }
                }
                page.records.push(Record {
                    source,
                    ordinal,
                    header: frame.header.clone(),
                    measurements: frame.measurements.clone(),
                    items,
                });
            }
        }
        Ok(page)
    }
}
