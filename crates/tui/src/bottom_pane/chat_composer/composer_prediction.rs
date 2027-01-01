use super::*;
use crate::app_event::AppEvent;
use hanafubuki_agent_session_types::{
    AgentComposerPrediction, AgentComposerPredictionRequest, AgentGeneration, AgentSessionId,
    AgentTurnId,
};
use ratatui::layout::{Position, Rect};
use ratatui::style::Stylize;
use ratatui::text::{Line, Span};
use ratatui::widgets::Widget;

pub(super) const PREDICTION_HINT: &str = "  [Tab/→ insert]";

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

    pub(crate) fn prediction_hint_rect(&self) -> Option<Rect> {
        self.prediction_hint_area.get()
    }

    pub(super) fn prediction_ghost(&self) -> Option<String> {
        (self.prediction_eligible() && self.is_empty() && self.prediction.accepted.is_none())
            .then(|| self.prediction.candidates.first().cloned())
            .flatten()
    }

    /// Returns the line to draw above the placeholder and records where the
    /// `[Tab/→ insert]` button landed, or `None` when no ghost is shown.
    pub(super) fn render_prediction_row(&self, area: Rect, buf: &mut ratatui::buffer::Buffer) {
        let Some(ghost) = self.prediction_ghost() else {
            self.prediction_hint_area.set(None);
            return;
        };
        let hint_width = unicode_width::UnicodeWidthStr::width(PREDICTION_HINT) as u16;
        if area.width < hint_width {
            let line = Line::from(Span::from(ghost).dim());
            line.render(area, buf);
            self.prediction_hint_area.set(None);
            return;
        }
        let budget = area.width - hint_width;
        let mut ghost_text = String::new();
        let mut used = 0_u16;
        for ch in ghost.chars() {
            let w = unicode_width::UnicodeWidthChar::width(ch).unwrap_or(0) as u16;
            if used + w > budget {
                break;
            }
            ghost_text.push(ch);
            used += w;
        }
        let hint_start = area.x + used;
        let line = Line::from(vec![
            Span::from(ghost_text).dim(),
            Span::from(PREDICTION_HINT).dim(),
        ]);
        line.render(area, buf);
        let rect = Rect::new(
            hint_start,
            area.y,
            hint_width.min(area.right() - hint_start),
            1,
        );
        if self.prediction_hint_area.get() != Some(rect) {
            self.prediction_press.borrow_mut().cancel();
        }
        self.prediction_hint_area.set(Some(rect));
    }

    pub(crate) fn prediction_mouse(
        &mut self,
        mouse: ratatui::crossterm::event::MouseEvent,
    ) -> bool {
        let Some(rect) = self.prediction_hint_area.get() else {
            self.prediction_press.borrow_mut().cancel();
            return false;
        };
        let over_hint = rect.contains(Position::new(mouse.column, mouse.row));
        let hits = if over_hint {
            vec![(rect, rect)]
        } else {
            Vec::new()
        };
        if self
            .prediction_press
            .borrow_mut()
            .click(mouse, &hits)
            .is_some()
        {
            self.prediction_hint_area.set(None);
            self.accept_prediction(KeyCode::Tab);
            return true;
        }
        // Keep the gesture that began on the hint, even when the pointer drags off it.
        self.prediction_press.borrow().origin().is_some()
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
        self.accept_prediction(key.code)
    }

    fn accept_prediction(&mut self, key: KeyCode) -> bool {
        if !matches!(key, KeyCode::Tab | KeyCode::Right)
            || !self.prediction_eligible()
            || self.prediction.candidates.is_empty()
        {
            return false;
        }
        let index = match self.prediction.accepted {
            None if self.is_empty() => 0,
            Some(accepted)
                if key == KeyCode::Tab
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
