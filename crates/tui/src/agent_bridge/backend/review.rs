//! Session-scoped code reviews on the selected runtime.
#[cfg(test)]
use super::Local;
use super::{BackendFuture, Remote, ReviewRun};
use hanafubuki_agent_session_types::AgentSessionId;

pub trait ReviewBackend {
    fn review_targets(
        &self,
        session: AgentSessionId,
    ) -> BackendFuture<'_, hanafubuki_agent_client_types::AgentReviewTargets>;
    fn start_review(
        &self,
        session_id: AgentSessionId,
        target: hanafubuki_agent_client_types::AgentReviewTarget,
    ) -> BackendFuture<'_, ReviewRun>;
    fn cancel_review(&self, session: AgentSessionId) -> BackendFuture<'_, ()>;
}

#[cfg(test)]
impl ReviewBackend for Local {
    fn review_targets(
        &self,
        session: AgentSessionId,
    ) -> BackendFuture<'_, hanafubuki_agent_client_types::AgentReviewTargets> {
        Box::pin(async move {
            self.agent
                .review_targets_for_session(session)
                .await
                .map_err(|error| error.to_string())
        })
    }
    fn start_review(
        &self,
        session_id: AgentSessionId,
        target: hanafubuki_agent_client_types::AgentReviewTarget,
    ) -> BackendFuture<'_, ReviewRun> {
        Box::pin(async move {
            Ok(match self.agent.start_review(session_id, target).await {
                Ok(output) => ReviewRun::Finished(Box::new(output)),
                Err(hanafubuki_agent_session_types::AgentError::Cancelled) => ReviewRun::Cancelled,
                Err(hanafubuki_agent_session_types::AgentError::FeatureUnavailable {
                    reason,
                    ..
                }) => ReviewRun::Unavailable(reason),
                Err(error) => return Err(error.to_string()),
            })
        })
    }
    fn cancel_review(&self, session: AgentSessionId) -> BackendFuture<'_, ()> {
        Box::pin(async move {
            self.agent
                .cancel_session_review(session)
                .await
                .map_err(|e| e.to_string())
        })
    }
}

impl ReviewBackend for Remote {
    fn review_targets(
        &self,
        session: AgentSessionId,
    ) -> BackendFuture<'_, hanafubuki_agent_client_types::AgentReviewTargets> {
        Box::pin(async move {
            let targets = self.service.review_targets(self.peer_of(session)?).await?;
            serde_json::from_value(targets).map_err(|e| e.to_string())
        })
    }
    fn start_review(
        &self,
        session_id: AgentSessionId,
        target: hanafubuki_agent_client_types::AgentReviewTarget,
    ) -> BackendFuture<'_, ReviewRun> {
        let (service, peer) = (self.service.clone(), self.peer_of(session_id));
        Box::pin(async move {
            let target = serde_json::to_value(target).map_err(|error| error.to_string())?;
            let output = service.review_start(peer?, target).await?;
            serde_json::from_value(output).map_err(|e| e.to_string())
        })
    }
    fn cancel_review(&self, session: AgentSessionId) -> BackendFuture<'_, ()> {
        Box::pin(async move {
            self.service
                .request(
                    hanafubuki_agent_app_server_protocol::method::METHOD_REVIEW_CANCEL,
                    &serde_json::json!({"sessionId":self.peer_of(session)?}),
                )
                .await
        })
    }
}
