use super::AgentBridge;
use crate::app_event::AppEvent;
use hanafubuki_agent_session_types::AgentComposerPredictionRequest;

impl AgentBridge {
    pub(crate) fn request_composer_prediction(&self, request: AgentComposerPredictionRequest) {
        if self.watch_only || self.session_id != Some(request.session_id) {
            return;
        }
        let backend = self.backend.clone();
        let sender = self.app_event_tx.clone();
        self.io.handle().spawn(async move {
            let result = backend.composer_prediction(request).await.ok().flatten();
            sender.send(AppEvent::ComposerPredictionReady(request, result));
        });
    }
    pub(crate) fn cancel_composer_prediction(&self, request: AgentComposerPredictionRequest) {
        let backend = self.backend.clone();
        self.io.handle().spawn(async move {
            let _ = backend.cancel_composer_prediction(request).await;
        });
    }
}
