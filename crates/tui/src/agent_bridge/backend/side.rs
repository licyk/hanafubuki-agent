#[cfg(test)]
use super::Local;
use super::{BackendFuture, Remote};
use hanafubuki_agent_app_server_protocol::{
    method,
    payload::{SessionIdParams, SideCloseParams, SideCreateParams, SidePromptParams},
};
use hanafubuki_agent_session_types::{
    AgentSessionId, AgentSessionRuntimeSnapshot, AgentSessionSummary,
};
pub trait SideBackend {
    fn open_side(
        &self,
        parent: AgentSessionId,
        saved: bool,
    ) -> BackendFuture<'_, AgentSessionRuntimeSnapshot>;
    fn close_side(&self, id: AgentSessionId, archive: bool) -> BackendFuture<'_, ()>;
    fn saved_side_chats(
        &self,
        parent: AgentSessionId,
    ) -> BackendFuture<'_, Vec<AgentSessionSummary>>;
    fn side_prompt(
        &self,
        parent: AgentSessionId,
        side: AgentSessionId,
    ) -> BackendFuture<'_, Option<(String, bool)>>;
}
#[cfg(test)]
impl SideBackend for Local {
    fn open_side(
        &self,
        parent: AgentSessionId,
        saved: bool,
    ) -> BackendFuture<'_, AgentSessionRuntimeSnapshot> {
        Box::pin(async move {
            self.agent
                .create_side_conversation(
                    parent,
                    if saved {
                        hanafubuki_agent_session_types::AgentSessionPersistence::Durable
                    } else {
                        hanafubuki_agent_session_types::AgentSessionPersistence::Ephemeral
                    },
                )
                .map_err(crate::agent_bridge::side::side_error)
        })
    }
    fn close_side(&self, id: AgentSessionId, archive: bool) -> BackendFuture<'_, ()> {
        Box::pin(async move {
            self.agent
                .close_side_conversation(id)
                .await
                .map_err(|e| e.to_string())?;
            if archive {
                let snapshot = self.agent.snapshot(id).map_err(|e| e.to_string())?;
                self.agent
                    .archive_session(id, snapshot.generation, snapshot.revision)
                    .map_err(|e| e.to_string())?;
            }
            Ok(())
        })
    }
    fn saved_side_chats(
        &self,
        parent: AgentSessionId,
    ) -> BackendFuture<'_, Vec<AgentSessionSummary>> {
        Box::pin(async move {
            self.agent
                .saved_side_conversations(parent)
                .map_err(|e| e.to_string())
        })
    }
    fn side_prompt(
        &self,
        parent: AgentSessionId,
        side: AgentSessionId,
    ) -> BackendFuture<'_, Option<(String, bool)>> {
        Box::pin(async move {
            self.agent
                .side_prompt(parent, side)
                .map_err(|e| e.to_string())
        })
    }
}
impl SideBackend for Remote {
    fn open_side(
        &self,
        parent: AgentSessionId,
        saved: bool,
    ) -> BackendFuture<'_, AgentSessionRuntimeSnapshot> {
        Box::pin(async move {
            let mut session: AgentSessionRuntimeSnapshot = self
                .service
                .request(
                    method::METHOD_SIDE_CREATE,
                    &SideCreateParams {
                        session_id: self.peer_of(parent)?,
                        saved,
                    },
                )
                .await?;
            self.service.drive(session.id.value());
            self.map_snapshot(&mut session);
            Ok(session)
        })
    }
    fn close_side(&self, id: AgentSessionId, archive: bool) -> BackendFuture<'_, ()> {
        Box::pin(async move {
            self.service
                .request(
                    method::METHOD_SIDE_CLOSE,
                    &SideCloseParams {
                        session_id: self.peer_of(id)?,
                        archive,
                    },
                )
                .await
        })
    }
    fn saved_side_chats(
        &self,
        parent: AgentSessionId,
    ) -> BackendFuture<'_, Vec<AgentSessionSummary>> {
        Box::pin(async move {
            let mut chats: Vec<AgentSessionSummary> = self
                .service
                .request(
                    method::METHOD_SIDE_LIST,
                    &SessionIdParams {
                        session_id: self.peer_of(parent)?,
                    },
                )
                .await?;
            for chat in &mut chats {
                self.map_summary(chat);
            }
            Ok(chats)
        })
    }
    fn side_prompt(
        &self,
        parent: AgentSessionId,
        side: AgentSessionId,
    ) -> BackendFuture<'_, Option<(String, bool)>> {
        Box::pin(async move {
            self.service
                .request(
                    method::METHOD_SIDE_PROMPT,
                    &SidePromptParams {
                        session_id: self.peer_of(parent)?,
                        side_id: self.peer_of(side)?,
                    },
                )
                .await
        })
    }
}
