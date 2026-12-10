//! Command-center actions use the same session controller as an opened chat.

use super::{workspace::block_on_backend, AgentBridge};
use hanafubuki_agent_client_types::AgentTaskAction;
use hanafubuki_agent_session_types::{
    AgentSessionId, AgentSessionOrigin, AgentSessionSummary, AgentSessionTitleRenameRequest,
};

impl AgentBridge {
    pub(crate) fn fork_listed(&self, session_id: AgentSessionId) -> Result<AgentSessionId, String> {
        let backend = self.backend.clone();
        block_on_backend(&self.io, move || async move {
            backend.load_session(session_id, 1).await?;
            backend.fork_at_head(session_id).await
        })
    }

    pub(crate) fn rename_listed(
        &self,
        session_id: AgentSessionId,
        title: String,
    ) -> Result<(), String> {
        let backend = self.backend.clone();
        block_on_backend(&self.io, move || async move {
            backend.load_session(session_id, 1).await?;
            let session = backend.read_snapshot(session_id).await?;
            backend
                .rename_session(AgentSessionTitleRenameRequest {
                    session_id,
                    generation: session.generation,
                    revision: session.revision,
                    title,
                })
                .await
                .map(drop)
        })
        .map_err(|error| format!("the session was not renamed: {error}"))
    }

    pub(crate) fn delete_listed(&self, session_id: AgentSessionId) -> Result<(), String> {
        let backend = self.backend.clone();
        block_on_backend(&self.io, move || async move {
            backend.load_session(session_id, 1).await?;
            backend.delete_session(session_id).await
        })
        .map_err(|error| format!("the session was not deleted: {error}"))
    }

    pub(crate) fn stop_listed(&self, session: &AgentSessionSummary) -> Result<(), String> {
        let backend = self.backend.clone();
        let id = session.session_id;
        if session.origin == Some(AgentSessionOrigin::Subagent) {
            let parent = session
                .parent_session_id
                .ok_or("the subagent has no parent")?;
            self.spawn(async move {
                backend.load_session(parent, 1).await?;
                backend
                    .control_task(parent, AgentTaskAction::CloseAgent { session_id: id })
                    .await?;
                Ok(None)
            });
            return Ok(());
        }
        let turn = block_on_backend(&self.io, move || async move {
            backend.load_session(id, 1).await?;
            Ok(backend.read_snapshot(id).await?.turn)
        })?
        .filter(|turn| !turn.phase.is_terminal())
        .ok_or("nothing runs there")?;
        let backend = self.backend.clone();
        self.spawn(async move {
            backend.cancel_turn(id, turn.id, turn.generation).await?;
            Ok(None)
        });
        Ok(())
    }
}
