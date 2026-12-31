#[cfg(test)]
use super::Local;
use super::{BackendFuture, Remote};
use hanafubuki_agent_app_server_protocol::{
    method,
    payload::{AdvisorActiveParams, AdvisorConsultParams, SessionIdParams},
};
use hanafubuki_agent_client_types::{AdvisorAnswer, AgentSessionStatusView};
use hanafubuki_agent_session_types::trajectory::{
    TrajectoryDetail, TrajectoryDetailRequest, TrajectoryPage, TrajectoryPageRequest,
};
use hanafubuki_agent_session_types::{
    AgentComposerPrediction, AgentComposerPredictionRequest, AgentSessionId,
};
pub trait SessionFeatures {
    fn composer_prediction(
        &self,
        _request: AgentComposerPredictionRequest,
    ) -> BackendFuture<'_, Option<AgentComposerPrediction>> {
        Box::pin(async { Ok(None) })
    }
    fn cancel_composer_prediction(
        &self,
        _request: AgentComposerPredictionRequest,
    ) -> BackendFuture<'_, ()> {
        Box::pin(async { Ok(()) })
    }
    fn supports_trajectory(&self) -> bool;
    fn trajectory_page(
        &self,
        request: TrajectoryPageRequest,
    ) -> BackendFuture<'_, Option<TrajectoryPage>>;
    fn trajectory_detail(
        &self,
        request: TrajectoryDetailRequest,
    ) -> BackendFuture<'_, Option<TrajectoryDetail>>;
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
    fn composer_prediction(
        &self,
        request: AgentComposerPredictionRequest,
    ) -> BackendFuture<'_, Option<AgentComposerPrediction>> {
        Box::pin(async move {
            self.agent
                .composer_prediction(request)
                .await
                .map_err(|e| e.to_string())
        })
    }
    fn cancel_composer_prediction(
        &self,
        request: AgentComposerPredictionRequest,
    ) -> BackendFuture<'_, ()> {
        self.agent
            .cancel_composer_prediction(request.session_id, request.composer_epoch);
        Box::pin(async { Ok(()) })
    }
    fn supports_trajectory(&self) -> bool {
        true
    }

    fn trajectory_page(
        &self,
        request: TrajectoryPageRequest,
    ) -> BackendFuture<'_, Option<TrajectoryPage>> {
        Box::pin(async move { local_feature(self.agent.trajectory_page(request).await) })
    }
    fn trajectory_detail(
        &self,
        request: TrajectoryDetailRequest,
    ) -> BackendFuture<'_, Option<TrajectoryDetail>> {
        Box::pin(async move { local_feature(self.agent.trajectory_detail(request).await) })
    }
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
#[cfg(test)]
fn local_feature<T>(
    result: Result<T, hanafubuki_agent_session_types::AgentError>,
) -> Result<Option<T>, String> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(hanafubuki_agent_session_types::AgentError::FeatureUnavailable { .. }) => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

impl SessionFeatures for Remote {
    fn composer_prediction(
        &self,
        mut request: AgentComposerPredictionRequest,
    ) -> BackendFuture<'_, Option<AgentComposerPrediction>> {
        Box::pin(async move {
            let local = request.session_id;
            request.session_id = AgentSessionId::new(self.peer_of(local)?);
            let mut answer: Option<AgentComposerPrediction> = self
                .service
                .request(method::METHOD_SESSION_COMPOSER_PREDICTION, &request)
                .await?;
            if let Some(prediction) = answer.as_mut() {
                if prediction.request != request {
                    return Ok(None);
                }
                prediction.request.session_id = local;
            }
            Ok(answer)
        })
    }
    fn cancel_composer_prediction(
        &self,
        mut request: AgentComposerPredictionRequest,
    ) -> BackendFuture<'_, ()> {
        Box::pin(async move {
            request.session_id = AgentSessionId::new(self.peer_of(request.session_id)?);
            self.service
                .request(method::METHOD_SESSION_COMPOSER_PREDICTION_CANCEL, &request)
                .await
        })
    }
    fn supports_trajectory(&self) -> bool {
        self.service
            .server()
            .is_some_and(|server| server.trajectory && server.trajectory_enabled)
    }

    fn trajectory_page(
        &self,
        mut request: TrajectoryPageRequest,
    ) -> BackendFuture<'_, Option<TrajectoryPage>> {
        Box::pin(async move {
            request.history.session_id =
                AgentSessionId::new(self.peer_of(request.history.session_id)?);
            let mut page: Option<TrajectoryPage> = self
                .service
                .request_feature(method::METHOD_SESSION_TRAJECTORY_PAGE, &request)
                .await?;
            if let Some(page) = &mut page {
                for row in &mut page.rows {
                    row.key.source = self.local_id(row.key.source.value());
                    row.child_session = row.child_session.map(|id| self.local_id(id).value());
                    for image in &mut row.images {
                        image.source_session_id = self.local_id(image.source_session_id.value());
                    }
                }
                for key in &mut page.matches {
                    key.source = self.local_id(key.source.value());
                }
            }
            Ok(page)
        })
    }

    fn trajectory_detail(
        &self,
        mut request: TrajectoryDetailRequest,
    ) -> BackendFuture<'_, Option<TrajectoryDetail>> {
        Box::pin(async move {
            request.page.history.session_id =
                AgentSessionId::new(self.peer_of(request.page.history.session_id)?);
            request.key.source = AgentSessionId::new(self.peer_of(request.key.source)?);
            let mut detail: Option<TrajectoryDetail> = self
                .service
                .request_feature(method::METHOD_SESSION_TRAJECTORY_DETAIL, &request)
                .await?;
            if let Some(detail) = &mut detail {
                if detail.key != request.key {
                    return Err("The server returned another trajectory entry.".into());
                }
                detail.key.source = self.local_id(detail.key.source.value());
            }
            Ok(detail)
        })
    }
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
