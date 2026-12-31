use super::*;
use crate::app_event::AppEvent;
use hanafubuki_agent_session_types::{
    AgentComposerPrediction, AgentComposerPredictionRequest, AgentGeneration, AgentSessionId,
    AgentTurnId,
};

#[derive(Default)]
pub(super) struct PredictionState {
    pending: Option<AgentComposerPredictionRequest>,
    candidates: Vec<String>,
    accepted: Option<usize>,
}

impl ChatComposer {
    fn prediction_eligible(&self) -> bool {
        self.has_focus
            && self.access == Access::Ready
            && !self.is_task_running
            && !self.is_compacting
            && !self.has_pending_input
            && !self.popup_active()
            && !self.history_search_active()
            && self.vim.search.input.is_none()
            && !self.external_editor_open
    }

    pub(crate) fn begin_composer_prediction(
        &mut self,
        session_id: AgentSessionId,
        turn_id: AgentTurnId,
        generation: AgentGeneration,
    ) -> Option<AgentComposerPredictionRequest> {
        if !self.prediction_eligible() || !self.is_empty() {
            return None;
        }
        self.clear_composer_prediction();
        let composer_epoch = (uuid::Uuid::new_v4().as_u128() & ((1u128 << 52) - 1)) as u64;
        let request = AgentComposerPredictionRequest {
            session_id,
            turn_id,
            generation,
            composer_epoch,
        };
        self.prediction.pending = Some(request);
        Some(request)
    }

    pub(crate) fn composer_prediction_ready(
        &mut self,
        request: AgentComposerPredictionRequest,
        result: Option<AgentComposerPrediction>,
    ) {
        if self.prediction.pending != Some(request) {
            return;
        }
        self.prediction.pending = None;
        if self.prediction_eligible() && self.is_empty() {
            if let Some(result) = result.filter(|value| value.request == request) {
                self.prediction.candidates = result.candidates;
            }
        }
    }

    pub(crate) fn clear_composer_prediction(&mut self) {
        if let Some(request) = self.prediction.pending.take() {
            self.app_event_tx
                .send(AppEvent::ComposerPredictionCancel(request));
        }
        self.prediction = PredictionState::default();
    }

    pub(super) fn prediction_ghost(&self) -> Option<String> {
        (self.prediction_eligible() && self.is_empty() && self.prediction.accepted.is_none())
            .then(|| self.prediction.candidates.first().cloned())
            .flatten()
    }

    pub(crate) fn handle_composer_prediction_key(&mut self, key: KeyEvent, now: Instant) -> bool {
        if !key.modifiers.is_empty() || !self.prediction_eligible() || self.vim_owns(&key, now) {
            return false;
        }
        if key.code == KeyCode::Esc {
            // Cancel even an in-flight request, but only a visible ghost owns
            // Escape. Otherwise keep normal editor/backtrack behavior: an
            // unsupported model may still have an invisible pending request.
            let visible = self.prediction_ghost().is_some();
            self.clear_composer_prediction();
            return visible;
        }
        if !matches!(key.code, KeyCode::Tab | KeyCode::Right)
            || self.prediction.candidates.is_empty()
        {
            return false;
        }
        let index = match self.prediction.accepted {
            None if self.is_empty() => 0,
            Some(accepted)
                if key.code == KeyCode::Tab
                    && self.prediction.candidates.len() > 1
                    && self.textarea.text() == self.prediction.candidates[accepted]
                    && self.textarea.cursor() == self.textarea.text().len() =>
            {
                (accepted + 1) % self.prediction.candidates.len()
            }
            _ => return false,
        };
        // Only a draft edit; no submit/queue path is entered. Keep alternatives
        // only while that same insertion remains untouched at the cursor end.
        let mut state = std::mem::take(&mut self.prediction);
        self.set_text_content(state.candidates[index].clone());
        state.accepted = Some(index);
        self.prediction = state;
        true
    }
}

#[cfg(test)]
mod tests;
