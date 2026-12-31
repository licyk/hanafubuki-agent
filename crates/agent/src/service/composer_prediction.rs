use super::AgentApplicationService;
use hanafubuki_agent_contracts::CancellationToken;
use hanafubuki_agent_kernel::{AgentError, AgentService, AgentSessionId};
use hanafubuki_agent_plugin_composer_prediction::{
    AgentComposerPrediction, AgentComposerPredictionRequest, ComposerPredictionPort,
    ComposerPredictionService, COMPOSER_PREDICTION_PLUGIN,
};
use std::{future::Future, pin::Pin, sync::Arc};

pub(super) struct PredictionPort(pub(super) AgentService);
impl ComposerPredictionPort for PredictionPort {
    fn sample(
        &self,
        request: AgentComposerPredictionRequest,
        prompt: String,
        cancellation: CancellationToken,
    ) -> Pin<Box<dyn Future<Output = Result<Option<String>, AgentError>> + Send + '_>> {
        Box::pin(self.0.sample_cached_side_turn(
            request.session_id,
            request.turn_id,
            request.generation,
            prompt,
            16_384,
            cancellation,
        ))
    }
}

impl AgentApplicationService {
    /// A preview for an empty, visible composer after the exact successful turn.
    /// A disabled or unsupported capability has no prediction.
    pub async fn composer_prediction(
        &self,
        request: AgentComposerPredictionRequest,
    ) -> Result<Option<AgentComposerPrediction>, AgentError> {
        match self.feature(COMPOSER_PREDICTION_PLUGIN, |service:Arc<ComposerPredictionService>| async move { service.predict(request).await }).await {
            Err(AgentError::FeatureUnavailable { .. }) => Ok(None),
            result => result,
        }
    }
    pub fn cancel_composer_prediction(&self, session_id: AgentSessionId, composer_epoch: u64) {
        if let Ok(service) = self
            .host
            .service::<ComposerPredictionService>(COMPOSER_PREDICTION_PLUGIN)
        {
            service.cancel(session_id, composer_epoch);
        }
    }
}
