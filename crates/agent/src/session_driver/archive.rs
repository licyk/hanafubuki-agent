//! Archive persisted descendants before their owner and stop their terminals.
use super::*;
use hanafubuki_agent_kernel::{AgentGeneration, AgentRevision};
use std::collections::VecDeque;

impl AgentSessionDriver {
    pub(crate) fn archive_session(
        &self,
        session_id: AgentSessionId,
        generation: AgentGeneration,
        revision: AgentRevision,
    ) -> Result<AgentSessionSummary, AgentError> {
        self.core.activate_session(session_id)?;
        let before = self.core.snapshot(session_id)?;
        if before.generation != generation {
            return Err(AgentError::StaleGeneration);
        }
        if before.revision != revision {
            return Err(AgentError::StaleRevision);
        }
        let descendants = self.persisted_descendants(session_id)?;
        self.release_ephemeral_children(session_id)?;
        for child in descendants.iter().rev() {
            self.release_ephemeral_children(child.session_id)?;
            if child.lifecycle == AgentSessionLifecycle::Available {
                self.archive_one(child.session_id)?;
            }
        }
        self.quiesce_background_terminals(session_id)?;
        let revision = self.core.snapshot(session_id)?.revision;
        self.core.archive_session(session_id, generation, revision)
    }

    /// Lets go of the live ephemeral children of `session_id`, whatever
    /// made them.
    pub(crate) fn release_ephemeral_children(
        &self,
        session_id: AgentSessionId,
    ) -> Result<(), AgentError> {
        for child in self.core.ephemeral_children(session_id, None) {
            self.release(child)?;
        }
        Ok(())
    }

    /// The persisted descendants of `session_id`, archived or not, each
    /// after its parent.
    pub(crate) fn persisted_descendants(
        &self,
        session_id: AgentSessionId,
    ) -> Result<Vec<AgentSessionSummary>, AgentError> {
        let mut descendants = Vec::new();
        let mut parents = VecDeque::from([session_id]);
        while let Some(parent) = parents.pop_front() {
            for lifecycle in [
                AgentSessionLifecycle::Available,
                AgentSessionLifecycle::Archived,
            ] {
                let mut cursor = None;
                loop {
                    let page = self.core.list_sessions_page(AgentSessionListRequest {
                        page_size: AGENT_SESSION_PAGE_SIZE_MAX,
                        cursor,
                        lifecycle,
                        parent: AgentSessionParentFilter::ChildrenOf(parent),
                        ..AgentSessionListRequest::default()
                    })?;
                    parents.extend(page.sessions.iter().map(|child| child.session_id));
                    descendants.extend(page.sessions);
                    let Some(next) = page.next_cursor else {
                        break;
                    };
                    cursor = Some(next);
                }
            }
        }
        Ok(descendants)
    }

    /// Archives one descendant at its current revision.
    fn archive_one(&self, session_id: AgentSessionId) -> Result<(), AgentError> {
        self.core.activate_session(session_id)?;
        self.quiesce_background_terminals(session_id)?;
        let current = self.core.snapshot(session_id)?;
        self.core
            .archive_session(session_id, current.generation, current.revision)
            .map(|_| ())
    }
}
