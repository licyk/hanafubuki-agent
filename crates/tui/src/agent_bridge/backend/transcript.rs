#[cfg(test)]
use super::Local;
use super::{BackendFuture, Remote};
use hanafubuki_agent_app_server_protocol::{
    method,
    payload::{SessionExportFileParams, SessionIdParams},
};
use hanafubuki_agent_client_types::AgentRecap;
use hanafubuki_agent_session_types::{AgentCompressionStatus, AgentSessionId};
use std::path::PathBuf;
pub trait TranscriptBackend {
    fn session_context(
        &self,
        id: AgentSessionId,
    ) -> BackendFuture<'_, hanafubuki_agent_session_types::AgentSessionContext>;
    fn export_text(&self, id: AgentSessionId) -> BackendFuture<'_, String>;
    fn export_path(&self, id: AgentSessionId) -> BackendFuture<'_, PathBuf>;
    fn export_file(&self, id: AgentSessionId, path: PathBuf) -> BackendFuture<'_, PathBuf>;
    fn last_answer(&self, id: AgentSessionId) -> BackendFuture<'_, Option<String>>;
    fn recap(&self, id: AgentSessionId) -> BackendFuture<'_, AgentRecap>;
    fn compression(&self, id: AgentSessionId) -> BackendFuture<'_, Option<AgentCompressionStatus>>;
}
#[cfg(test)]
impl TranscriptBackend for Local {
    fn session_context(
        &self,
        id: AgentSessionId,
    ) -> BackendFuture<'_, hanafubuki_agent_session_types::AgentSessionContext> {
        Box::pin(async move {
            self.agent
                .session_context(id)
                .await
                .map_err(|e| e.to_string())
        })
    }
    fn export_text(&self, id: AgentSessionId) -> BackendFuture<'_, String> {
        Box::pin(async move {
            self.agent
                .export_session_markdown(id)
                .map_err(|e| e.to_string())
        })
    }
    fn export_path(&self, id: AgentSessionId) -> BackendFuture<'_, PathBuf> {
        Box::pin(async move {
            self.agent
                .suggested_export_path(id)
                .await
                .map_err(|e| e.to_string())
        })
    }
    fn export_file(&self, id: AgentSessionId, path: PathBuf) -> BackendFuture<'_, PathBuf> {
        Box::pin(async move {
            self.agent
                .export_session_file(id, path.to_string_lossy().into_owned())
                .await
        })
    }
    fn last_answer(&self, id: AgentSessionId) -> BackendFuture<'_, Option<String>> {
        Box::pin(async move {
            self.agent
                .last_assistant_answer(id)
                .map_err(|e| e.to_string())
        })
    }
    fn recap(&self, id: AgentSessionId) -> BackendFuture<'_, AgentRecap> {
        Box::pin(async move {
            self.agent.recap_session(id).await.map_err(|e| match e {
                hanafubuki_agent_session_types::AgentError::FeatureUnavailable {
                    reason, ..
                } => {
                    format!("recaps are unavailable: {reason}")
                }
                error => format!("no recap: {error}"),
            })
        })
    }
    fn compression(&self, id: AgentSessionId) -> BackendFuture<'_, Option<AgentCompressionStatus>> {
        Box::pin(async move { self.agent.compression_status(id).map_err(|e| e.to_string()) })
    }
}
impl TranscriptBackend for Remote {
    fn session_context(
        &self,
        id: AgentSessionId,
    ) -> BackendFuture<'_, hanafubuki_agent_session_types::AgentSessionContext> {
        Box::pin(async move {
            self.service
                .request(
                    method::METHOD_SESSION_CONTEXT,
                    &SessionIdParams {
                        session_id: self.peer_of(id)?,
                    },
                )
                .await
        })
    }
    fn export_text(&self, id: AgentSessionId) -> BackendFuture<'_, String> {
        Box::pin(async move {
            self.service
                .request(
                    method::METHOD_SESSION_EXPORT,
                    &SessionIdParams {
                        session_id: self.peer_of(id)?,
                    },
                )
                .await
        })
    }
    fn export_path(&self, id: AgentSessionId) -> BackendFuture<'_, PathBuf> {
        Box::pin(async move {
            self.service
                .request(
                    method::METHOD_SESSION_EXPORT_PATH,
                    &SessionIdParams {
                        session_id: self.peer_of(id)?,
                    },
                )
                .await
        })
    }
    fn export_file(&self, id: AgentSessionId, path: PathBuf) -> BackendFuture<'_, PathBuf> {
        Box::pin(async move {
            self.service
                .request(
                    method::METHOD_SESSION_EXPORT_FILE,
                    &SessionExportFileParams {
                        session_id: self.peer_of(id)?,
                        path: path.to_string_lossy().into_owned(),
                    },
                )
                .await
        })
    }
    fn last_answer(&self, id: AgentSessionId) -> BackendFuture<'_, Option<String>> {
        Box::pin(async move {
            self.service
                .request(
                    method::METHOD_SESSION_LAST_ANSWER,
                    &SessionIdParams {
                        session_id: self.peer_of(id)?,
                    },
                )
                .await
        })
    }
    fn recap(&self, id: AgentSessionId) -> BackendFuture<'_, AgentRecap> {
        Box::pin(async move {
            self.service
                .request(
                    method::METHOD_SESSION_RECAP,
                    &SessionIdParams {
                        session_id: self.peer_of(id)?,
                    },
                )
                .await
        })
    }
    fn compression(&self, id: AgentSessionId) -> BackendFuture<'_, Option<AgentCompressionStatus>> {
        Box::pin(async move {
            self.service
                .request(
                    method::METHOD_SESSION_COMPRESSION,
                    &SessionIdParams {
                        session_id: self.peer_of(id)?,
                    },
                )
                .await
        })
    }
}
