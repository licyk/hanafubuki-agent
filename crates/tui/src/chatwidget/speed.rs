use hanafubuki_agent_session_types::AgentMessageId;

use super::ChatWidget;

impl ChatWidget {
    pub(super) fn message_completed(&mut self, id: AgentMessageId) {
        if self.assistant_message == Some(id) {
            self.finish_message();
        }
    }

    pub(super) fn plan_completed(&mut self, id: AgentMessageId) {
        self.completed_plan = Some(id);
        self.finish_plan();
    }

    pub(super) fn set_generation_speed(&mut self, tokens: u64, millis: u64) {
        if tokens == 0 || millis == 0 {
            return;
        }
        self.appearance.values_mut().token_speed = Some(tokens as f64 / (millis as f64 / 1_000.0));
        self.request_redraw();
    }

    #[cfg(test)]
    pub(crate) fn thinking_duration_at(
        &self,
        now: Option<std::time::Instant>,
    ) -> Option<std::time::Duration> {
        let status = self.bottom_pane.status_widget()?;
        now.map_or_else(
            || status.thinking_duration(),
            |now| status.thinking_duration_at(now),
        )
    }
}
