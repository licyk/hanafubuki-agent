use super::*;
use hanafubuki_agent_session_types::{
    AgentComposerPrediction, AgentComposerPredictionRequest, AgentEvent, AgentEventKind,
};

impl App {
    pub(super) fn handle_agent_prediction_event(&mut self, event: AgentEvent) {
        let candidate = match &event.kind {
            AgentEventKind::TurnCompleted {
                final_answer_message_id: Some(_),
                ..
            } => event
                .turn_id
                .map(|turn_id| (event.session_id, turn_id, event.generation)),
            _ => None,
        };
        if let Some(update) = self.bridge.event(event) {
            self.chat_widget.handle_turn_update(update);
            if !self.alt_screen_open() && !self.bridge.watch_only {
                if let Some((session_id, turn_id, generation)) = candidate {
                    if let Some(request) = self
                        .chat_widget
                        .begin_composer_prediction(session_id, turn_id, generation)
                    {
                        self.bridge.request_composer_prediction(request);
                    }
                }
            }
        }
    }

    pub(super) fn handle_prediction_ready(
        &mut self,
        request: AgentComposerPredictionRequest,
        result: Option<AgentComposerPrediction>,
    ) {
        if !self.alt_screen_open()
            && self.bridge.session_id() == Some(request.session_id)
            && !self.bridge.watch_only
        {
            self.chat_widget.composer_prediction_ready(request, result);
        }
    }
    // A focused composer owns these three suggestion keys before the global
    // keymap converts Esc into the edit-previous action.
    pub(super) fn claim_prediction_key(
        &mut self,
        key: ratatui::crossterm::event::KeyEvent,
        at: Instant,
    ) -> bool {
        use ratatui::crossterm::event::KeyEventKind;
        if key.kind == KeyEventKind::Release
            || self.alt_screen_open()
            || self.workspace.tasks.is_some()
            || self.workspace.sidebar.owns_input()
            || self.workspace.second_focused()
            || self.workspace.center_dock.focused
            || self.transcript_view.has_active_interaction()
            || self.chat_widget.selected_text(None).is_some()
            || self.chat_widget.paste_pending()
        {
            return false;
        }
        if self.chat_widget.claim_composer_prediction_key(key, at) {
            self.reset_backtrack();
            self.schedule_frame(at);
            true
        } else {
            false
        }
    }
}
