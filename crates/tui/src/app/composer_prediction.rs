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
}
