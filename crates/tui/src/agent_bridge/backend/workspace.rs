#[cfg(test)]
use super::Local;
use super::{BackendFuture, Remote};
use hanafubuki_agent_app_server_protocol::{method, payload::FsRootsParams};
use hanafubuki_agent_client_types::AgentWorktree;
use hanafubuki_agent_session_types::AgentSessionId;
use std::path::PathBuf;
pub trait WorkspaceBackend {
    fn worktree_availability(
        &self,
        session: Option<AgentSessionId>,
    ) -> BackendFuture<'_, Option<String>>;
    fn worktree_list(
        &self,
        session: Option<AgentSessionId>,
    ) -> BackendFuture<'_, Vec<AgentWorktree>>;
    fn worktree_remove(
        &self,
        session: Option<AgentSessionId>,
        path: PathBuf,
    ) -> BackendFuture<'_, ()>;
    fn prepare_worktree_directory(&self, path: PathBuf) -> Result<Vec<PathBuf>, String>;
    fn display_diff(&self, session: Option<AgentSessionId>) -> BackendFuture<'_, Option<String>>;
}
#[cfg(test)]
impl WorkspaceBackend for Local {
    fn worktree_availability(
        &self,
        session: Option<AgentSessionId>,
    ) -> BackendFuture<'_, Option<String>> {
        Box::pin(async move {
            self.agent
                .worktree_unavailability(session)
                .await
                .map_err(|e| e.to_string())
        })
    }
    fn worktree_list(
        &self,
        session: Option<AgentSessionId>,
    ) -> BackendFuture<'_, Vec<AgentWorktree>> {
        Box::pin(async move {
            match session {
                Some(id) => self.agent.worktree_list_for_session(id).await,
                None => self.agent.worktree_list().await,
            }
            .map_err(|e| e.to_string())
        })
    }
    fn worktree_remove(
        &self,
        session: Option<AgentSessionId>,
        path: PathBuf,
    ) -> BackendFuture<'_, ()> {
        Box::pin(async move {
            match session {
                Some(id) => self.agent.worktree_remove_for_session(id, path).await,
                None => self.agent.worktree_remove(path).await,
            }
            .map_err(|e| e.to_string())
        })
    }
    fn prepare_worktree_directory(&self, path: PathBuf) -> Result<Vec<PathBuf>, String> {
        self.runtime
            .set_working_directory(&path)
            .map(|roots| roots.into_vec())
    }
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
    fn worktree_availability(
        &self,
        session: Option<AgentSessionId>,
    ) -> BackendFuture<'_, Option<String>> {
        Box::pin(async move {
            self.service
                .request(
                    method::METHOD_WORKTREE_AVAILABILITY,
                    &FsRootsParams {
                        session_id: session.map(|id| self.peer_of(id)).transpose()?,
                    },
                )
                .await
        })
    }
    fn worktree_list(
        &self,
        session: Option<AgentSessionId>,
    ) -> BackendFuture<'_, Vec<AgentWorktree>> {
        Box::pin(async move {
            let mut rows: Vec<AgentWorktree> = self
                .service
                .request(
                    method::METHOD_WORKTREE_LIST,
                    &FsRootsParams {
                        session_id: session.map(|id| self.peer_of(id)).transpose()?,
                    },
                )
                .await?;
            for row in &mut rows {
                row.owner = row.owner.map(|id| self.local_id(id.value()));
            }
            Ok(rows)
        })
    }
    fn worktree_remove(
        &self,
        session: Option<AgentSessionId>,
        path: PathBuf,
    ) -> BackendFuture<'_, ()> {
        Box::pin(async move {
            self.service
                .request(
                    method::METHOD_WORKTREE_REMOVE,
                    &hanafubuki_agent_app_server_protocol::payload::WorktreeRemoveParams {
                        session_id: session.map(|id| self.peer_of(id)).transpose()?,
                        path: path.to_string_lossy().into_owned(),
                    },
                )
                .await
        })
    }
    fn prepare_worktree_directory(&self, path: PathBuf) -> Result<Vec<PathBuf>, String> {
        Ok(vec![path])
    }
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
