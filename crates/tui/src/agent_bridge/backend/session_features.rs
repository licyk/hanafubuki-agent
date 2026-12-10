#[cfg(test)]
use super::Local;
use super::{BackendFuture, Remote};
use hanafubuki_agent_app_server_protocol::{
    method,
    payload::{AdvisorActiveParams, AdvisorConsultParams, SessionIdParams},
};
use hanafubuki_agent_client_types::{AdvisorAnswer, AgentSessionStatusView};
use hanafubuki_agent_session_types::AgentSessionId;
pub trait SessionFeatures {
    fn session_status_view(&self, id: AgentSessionId) -> BackendFuture<'_, AgentSessionStatusView>;
    fn suggest_title(&self, id: AgentSessionId) -> BackendFuture<'_, String>;
    fn consult_advisor(
        &self,
        id: AgentSessionId,
        question: String,
    ) -> BackendFuture<'_, AdvisorAnswer>;
    fn set_advisor_active(&self, id: AgentSessionId, active: bool) -> BackendFuture<'_, ()>;
}
#[cfg(test)]
impl SessionFeatures for Local {
    fn session_status_view(&self, id: AgentSessionId) -> BackendFuture<'_, AgentSessionStatusView> {
        Box::pin(async move {
            self.agent
                .session_status_view(id)
                .map_err(|e| e.to_string())
        })
    }
    fn suggest_title(&self, id: AgentSessionId) -> BackendFuture<'_, String> {
        Box::pin(async move {
            self.agent
                .suggest_session_title(id)
                .await
                .map_err(|e| e.to_string())
        })
    }
    fn consult_advisor(
        &self,
        id: AgentSessionId,
        question: String,
    ) -> BackendFuture<'_, AdvisorAnswer> {
        Box::pin(async move {
            self.agent
                .consult_advisor(id, question, Default::default())
                .await
                .map_err(|e| e.to_string())
        })
    }
    fn set_advisor_active(&self, id: AgentSessionId, active: bool) -> BackendFuture<'_, ()> {
        Box::pin(async move {
            self.agent
                .set_advisor_active(id, active)
                .await
                .map_err(|e| e.to_string())
        })
    }
}
impl SessionFeatures for Remote {
    fn session_status_view(&self, id: AgentSessionId) -> BackendFuture<'_, AgentSessionStatusView> {
        Box::pin(async move {
            let mut view: AgentSessionStatusView = self
                .service
                .request(
                    method::METHOD_SESSION_STATUS_VIEW,
                    &SessionIdParams {
                        session_id: self.peer_of(id)?,
                    },
                )
                .await?;
            self.map_snapshot(&mut view.session);
            Ok(view)
        })
    }
    fn suggest_title(&self, id: AgentSessionId) -> BackendFuture<'_, String> {
        Box::pin(async move {
            self.service
                .request(
                    method::METHOD_SESSION_TITLE_SUGGEST,
                    &SessionIdParams {
                        session_id: self.peer_of(id)?,
                    },
                )
                .await
        })
    }
    fn consult_advisor(
        &self,
        id: AgentSessionId,
        question: String,
    ) -> BackendFuture<'_, AdvisorAnswer> {
        Box::pin(async move {
            self.service
                .request(
                    method::METHOD_ADVISOR_CONSULT,
                    &AdvisorConsultParams {
                        session_id: self.peer_of(id)?,
                        question,
                    },
                )
                .await
        })
    }
    fn set_advisor_active(&self, id: AgentSessionId, active: bool) -> BackendFuture<'_, ()> {
        Box::pin(async move {
            self.service
                .request(
                    method::METHOD_ADVISOR_ACTIVE,
                    &AdvisorActiveParams {
                        session_id: self.peer_of(id)?,
                        active,
                    },
                )
                .await
        })
    }
}
