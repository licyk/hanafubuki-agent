// Modified from OpenAI Codex rust-v0.93.0 (Apache-2.0).

use super::*;

impl ChatWidget {
    pub(crate) fn begin_composer_prediction(
        &mut self,
        session_id: hanafubuki_agent_session_types::AgentSessionId,
        turn_id: hanafubuki_agent_session_types::AgentTurnId,
        generation: hanafubuki_agent_session_types::AgentGeneration,
    ) -> Option<hanafubuki_agent_session_types::AgentComposerPredictionRequest> {
        if self.has_pending_input() || self.is_task_running() || !self.no_modal_or_popup_active() {
            return None;
        }
        self.bottom_pane
            .composer
            .begin_composer_prediction(session_id, turn_id, generation)
    }
    pub(crate) fn composer_prediction_ready(
        &mut self,
        request: hanafubuki_agent_session_types::AgentComposerPredictionRequest,
        result: Option<hanafubuki_agent_session_types::AgentComposerPrediction>,
    ) {
        if self.no_modal_or_popup_active() {
            self.bottom_pane
                .composer
                .composer_prediction_ready(request, result);
        } else {
            self.bottom_pane.composer.clear_composer_prediction();
        }
        self.frame_requester.schedule_frame();
    }
    pub(crate) fn clear_composer_prediction(&mut self) {
        self.bottom_pane.composer.clear_composer_prediction();
    }

    pub(crate) fn has_composer_prediction_hint(&self) -> bool {
        self.bottom_pane.composer.prediction_hint_rect().is_some()
    }
    pub(crate) fn composer_is_empty(&self) -> bool {
        self.bottom_pane.composer_is_empty()
    }

    /// Whether the composer has the keys: no popup, approval, question or
    /// command view is open.
    pub(crate) fn no_modal_or_popup_active(&self) -> bool {
        self.bottom_pane.no_modal_or_popup_active()
    }
    pub(crate) fn claim_composer_prediction_key(&mut self, key: KeyEvent, at: Instant) -> bool {
        if self.no_modal_or_popup_active()
            && self
                .bottom_pane
                .composer
                .handle_composer_prediction_key(key, at)
        {
            self.frame_requester.schedule_frame();
            true
        } else {
            false
        }
    }
}
