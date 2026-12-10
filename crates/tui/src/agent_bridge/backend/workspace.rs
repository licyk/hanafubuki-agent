use super::{BackendFuture, Local, Remote};
use hanafubuki_agent::AgentSessionId;
use hanafubuki_agent_app_server_protocol::{method, payload::FsRootsParams};
pub trait WorkspaceBackend {
    fn display_diff(&self, session: Option<AgentSessionId>) -> BackendFuture<'_, Option<String>>;
}
impl WorkspaceBackend for Local {
    fn display_diff(&self, session: Option<AgentSessionId>) -> BackendFuture<'_, Option<String>> {
        Box::pin(async move {
            self.agent
                .display_diff(session)
                .await
                .map_err(|e| e.to_string())
        })
    }
}
impl WorkspaceBackend for Remote {
    fn display_diff(&self, session: Option<AgentSessionId>) -> BackendFuture<'_, Option<String>> {
        Box::pin(async move {
            self.service
                .request(
                    method::METHOD_FS_DIFF,
                    &FsRootsParams {
                        session_id: session.map(|id| self.peer_of(id)).transpose()?,
                    },
                )
                .await
        })
    }
}
