//! Taking ownership and reading the recorded workspace are separate operations.
//! The latter is valid only once the server knows this connection's session.

use super::{AgentBackend, BackendFuture, Remote};
use hanafubuki_agent_session_types::{AgentSessionId, AgentSessionRuntimeSnapshot};
use std::path::PathBuf;

pub struct LoadedSession {
    pub runtime: AgentSessionRuntimeSnapshot,
    pub has_model: bool,
}

pub trait ResumeBackend {
    fn load_session(
        &self,
        session: AgentSessionId,
        page_size: usize,
    ) -> BackendFuture<'_, LoadedSession>;
    fn load_for_display(
        &self,
        session: AgentSessionId,
        page_size: usize,
    ) -> BackendFuture<'_, LoadedSession> {
        self.load_session(session, page_size)
    }
    fn session_cwd(&self, session: AgentSessionId) -> BackendFuture<'_, Option<String>>;
    fn resume_workspace(
        &self,
        session: AgentSessionId,
        root: PathBuf,
        additional: Vec<PathBuf>,
    ) -> BackendFuture<'_, Vec<PathBuf>>;
}

#[cfg(test)]
impl ResumeBackend for super::Local {
    fn load_session(
        &self,
        id: AgentSessionId,
        page_size: usize,
    ) -> BackendFuture<'_, LoadedSession> {
        Box::pin(async move {
            let opened = self
                .agent
                .open_session(id, page_size)
                .map_err(|e| e.to_string())?;
            Ok(LoadedSession {
                has_model: !opened.runtime.model.is_empty(),
                runtime: opened.runtime,
            })
        })
    }

    fn session_cwd(&self, id: AgentSessionId) -> BackendFuture<'_, Option<String>> {
        Box::pin(async move {
            self.agent
                .session_summary(id)
                .map(|s| s.cwd)
                .map_err(|e| e.to_string())
        })
    }

    fn resume_workspace(
        &self,
        id: AgentSessionId,
        root: PathBuf,
        additional: Vec<PathBuf>,
    ) -> BackendFuture<'_, Vec<PathBuf>> {
        Box::pin(async move {
            let snapshot = self.read_snapshot(id).await?;
            self.agent
                .set_session_workspace(hanafubuki_agent::AgentSessionWorkspaceRequest {
                    session_id: id,
                    generation: snapshot.generation,
                    revision: snapshot.revision,
                    paths: std::iter::once(root)
                        .chain(additional)
                        .map(|p| p.to_string_lossy().into_owned())
                        .collect(),
                })?;
            self.workspace_roots(Some(id)).await
        })
    }
}

impl Remote {
    fn resume_session(
        &self,
        id: AgentSessionId,
        display: bool,
    ) -> BackendFuture<'_, LoadedSession> {
        Box::pin(async move {
            let peer = self.peer_of(id)?;
            let opening = display.then(|| self.opening(peer));
            let mut answer = self.service.resume_from(peer, None).await?;
            // Whether this connection may write the session as it joins:
            // shared, or exclusive with it or another connection as the
            // controller.
            if let Some(can_write) = answer
                .get("control")
                .and_then(|control| control.get("canWrite"))
                .and_then(serde_json::Value::as_bool)
            {
                let session = self.local_id(peer);
                self.send(crate::app_event::AppEvent::AgentReply(
                    crate::agent_bridge::AgentReply::SessionControl {
                        session_id: session,
                        can_write,
                    },
                ));
            }
            let has_model = answer
                .get("hasModel")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(true);
            let snapshot = answer
                .get_mut("snapshot")
                .map(serde_json::Value::take)
                .and_then(|value| {
                    serde_json::from_value::<AgentSessionRuntimeSnapshot>(value).ok()
                });
            let runtime = match snapshot {
                Some(snapshot) => self.snapshot_for(peer, snapshot)?,
                // A peer can take over the session without providing a usable
                // snapshot. Read just the missing state without taking it twice.
                None => self.read_snapshot(id).await?,
            };
            if let Some(opening) = opening {
                opening.resume(runtime.next_event_sequence.value(), answer);
            }
            Ok(LoadedSession { runtime, has_model })
        })
    }
}
impl ResumeBackend for Remote {
    fn load_session(
        &self,
        id: AgentSessionId,
        _page_size: usize,
    ) -> BackendFuture<'_, LoadedSession> {
        self.resume_session(id, false)
    }

    fn load_for_display(
        &self,
        id: AgentSessionId,
        _page_size: usize,
    ) -> BackendFuture<'_, LoadedSession> {
        self.resume_session(id, true)
    }

    fn session_cwd(&self, id: AgentSessionId) -> BackendFuture<'_, Option<String>> {
        Box::pin(async move { self.service.working_directory(self.peer_of(id)?).await })
    }

    fn resume_workspace(
        &self,
        id: AgentSessionId,
        root: PathBuf,
        additional: Vec<PathBuf>,
    ) -> BackendFuture<'_, Vec<PathBuf>> {
        Box::pin(async move {
            let roots = self
                .service
                .set_workspace_roots(
                    self.peer_of(id)?,
                    &root.to_string_lossy(),
                    additional
                        .iter()
                        .map(|p| p.to_string_lossy().into_owned())
                        .collect(),
                )
                .await?;
            if roots.is_empty() {
                return self.workspace_roots(Some(id)).await;
            }
            Ok(roots.into_iter().map(PathBuf::from).collect())
        })
    }
}
