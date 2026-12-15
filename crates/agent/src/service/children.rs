//! A session's children: its side conversation, and what archiving or
//! deleting a session does to the children it has.

use std::collections::VecDeque;

use super::AgentApplicationService;
use crate::side_conversation::side_conversation_context;
use hanafubuki_agent_kernel::{
    AgentChildSessionBase, AgentChildSessionRequest, AgentError, AgentSessionId,
    AgentSessionLifecycle, AgentSessionListRequest, AgentSessionOrigin, AgentSessionParentFilter,
    AgentSessionPersistence, AgentSessionRuntimeSnapshot, AgentSessionSummary,
    AGENT_SESSION_PAGE_SIZE_MAX,
};

impl AgentApplicationService {
    /// Opens the side conversation of `parent`: an ephemeral fork of its
    /// history at its last turn boundary (before the turn it runs, if one
    /// does), with the side policy and the boundary its model reads first.
    /// Reuses the oldest temporary side chat when one is already open.
    /// Turns run on it through [`Self::submit_turn_with_sink`]; it is never
    /// listed and is gone once closed or when the Agent stops.
    pub fn open_side_conversation(
        &self,
        parent: AgentSessionId,
    ) -> Result<AgentSessionRuntimeSnapshot, AgentError> {
        let _opening = self.side_conversations.lock();
        if let Some(side) = self
            .core
            .ephemeral_children(parent, Some(AgentSessionOrigin::Side))
            .first()
        {
            return self.core.snapshot(*side);
        }
        self.create_side_conversation(parent, AgentSessionPersistence::Ephemeral)
    }

    /// Creates a new side chat. A durable one is attached to its parent and
    /// can be reopened after its tab closes or the application restarts.
    pub fn create_side_conversation(
        &self,
        parent: AgentSessionId,
        persistence: AgentSessionPersistence,
    ) -> Result<AgentSessionRuntimeSnapshot, AgentError> {
        self.activate_session(parent)?;
        self.driver.create_child(AgentChildSessionRequest {
            parent_session_id: parent,
            origin: AgentSessionOrigin::Side,
            persistence,
            base: AgentChildSessionBase::ParentHead,
            context: side_conversation_context(),
            scope: Default::default(),
            role_instructions: None,
        })
    }

    /// Lists the saved side chats attached to this parent, oldest first.
    pub fn saved_side_conversations(
        &self,
        parent: AgentSessionId,
    ) -> Result<Vec<AgentSessionSummary>, AgentError> {
        self.driver.children(parent, AgentSessionOrigin::Side)
    }

    /// Most recent input written by this side chat. Inherited parent history stays hidden.
    pub fn side_prompt(
        &self,
        parent: AgentSessionId,
        side: AgentSessionId,
    ) -> Result<Option<(String, bool)>, AgentError> {
        let session = self.snapshot(side)?;
        if session.origin != Some(AgentSessionOrigin::Side)
            || session.parent_session_id != Some(parent)
        {
            return Err(AgentError::InvalidInput(
                "the side chat belongs to another conversation".into(),
            ));
        }
        let mut request = crate::AgentTranscriptPageRequest {
            session_id: side,
            page_size: 64,
            cursor: None,
            direction: crate::AgentHistorySortDirection::Descending,
            through_revision: None,
        };
        loop {
            let page = self.read_transcript_page(request.clone())?;
            for item in page.items {
                if item.source_session_id != side {
                    return Ok(None);
                }
                match item.content {
                    crate::ConversationItem::UserMessage { text, images }
                    | crate::ConversationItem::SteeringMessage { text, images, .. }
                        if !text.trim().is_empty() || !images.is_empty() =>
                    {
                        return Ok(Some((text, !images.is_empty())))
                    }
                    _ => {}
                }
            }
            let Some(cursor) = page.older_cursor else {
                return Ok(None);
            };
            request.cursor = Some(cursor);
            request.through_revision = Some(page.through_revision);
        }
    }

    /// Interrupts the side chat and stops its terminals. A temporary chat is
    /// dropped; a saved chat keeps its history.
    pub async fn close_side_conversation(&self, side: AgentSessionId) -> Result<(), AgentError> {
        let core = self.core.clone();
        let snapshot = hanafubuki_agent_foundation::blocking::run_blocking_operation(
            self.blocking.as_ref(),
            "open side conversation for close",
            move || {
                core.activate_session(side)?;
                core.snapshot(side)
            },
        )
        .await
        .map_err(AgentError::Persistence)??;
        if snapshot.origin != Some(AgentSessionOrigin::Side) {
            return Err(AgentError::InvalidInput(format!(
                "Agent session {side} is not a side conversation"
            )));
        }
        self.driver.close(side).await?;
        // After releasing a temporary chat its own hint can no longer resolve the parent.
        if let Some(parent) = snapshot.parent_session_id {
            self.wakes.feed.hint(parent);
        }
        Ok(())
    }

    /// Lets go of the live ephemeral children of `session_id`, whatever
    /// made them.
    pub(super) fn release_ephemeral_children(
        &self,
        session_id: AgentSessionId,
    ) -> Result<(), AgentError> {
        for child in self.core.ephemeral_children(session_id, None) {
            self.driver.release(child)?;
        }
        Ok(())
    }

    /// The persisted descendants of `session_id`, archived or not, each
    /// after its parent.
    pub(super) fn persisted_descendants(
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
    pub(super) fn archive_one(&self, session_id: AgentSessionId) -> Result<(), AgentError> {
        self.activate_session(session_id)?;
        self.quiesce_background_terminals(session_id)?;
        let current = self.core.snapshot(session_id)?;
        self.core
            .archive_session(session_id, current.generation, current.revision)
            .map(|_| ())
    }
}
