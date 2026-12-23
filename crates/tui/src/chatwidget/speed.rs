//! The status line's `token-speed` item: the last response's output speed,
//! output tokens per second of generation, as deepseek-harness's TPS is
//! computed — the output tokens of the response over the time from its
//! first output token to its message's end, waiting and the time to the
//! first token left out.

use std::time::Instant;

use hanafubuki_agent_session_types::AgentMessageId;

use super::ChatWidget;

/// The current step's generation clock, and the last measured speed.
#[derive(Default)]
pub(super) struct SpeedClock {
    /// When the step's first output token arrived.
    first_token: Option<Instant>,
    /// How long the last finished step generated, waiting for its usage.
    decode_millis: Option<u64>,
    /// The session's output tokens at the last commit seen: a refresh that
    /// reports the same total is not a new response's usage.
    seen_output: Option<u64>,
    /// The last measured speed, tokens per second.
    last: Option<f64>,
}

impl SpeedClock {
    /// An output token arrived: the step's generation starts at its first.
    pub(super) fn output_token(&mut self, delta: &str, now: Instant) {
        if !delta.is_empty() {
            self.first_token.get_or_insert(now);
        }
    }

    /// The step's message ended: its generation lasted until now.
    pub(super) fn message_completed(&mut self, now: Instant) {
        if let Some(first) = self.first_token.take() {
            self.decode_millis = Some(
                u64::try_from(now.saturating_duration_since(first).as_millis()).unwrap_or(u64::MAX),
            );
        }
    }

    /// The status refreshed with the session's output tokens and the last
    /// response's: the speed that response was generated at, when it is a
    /// new commit and the step's generation time is known.
    pub(super) fn usage(
        &mut self,
        total_output_tokens: u64,
        last_output_tokens: u64,
    ) -> Option<f64> {
        if self.seen_output == Some(total_output_tokens) {
            return self.last;
        }
        self.seen_output = Some(total_output_tokens);
        let Some(decode) = self.decode_millis.take() else {
            return self.last;
        };
        if decode == 0 || last_output_tokens == 0 {
            return self.last;
        }
        let speed = last_output_tokens as f64 / (decode as f64 / 1_000.0);
        self.last = Some(speed);
        self.last
    }

    /// Drops what an unfinished step left: a new turn measures its own.
    pub(super) fn reset(&mut self) {
        self.first_token = None;
        self.decode_millis = None;
    }
}

impl ChatWidget {
    /// An output token of the current step: a text, reasoning or plan delta.
    pub(super) fn observe_output_token(&mut self, delta: &str) {
        self.speed.output_token(delta, Instant::now());
    }

    /// The same, for a token whose arrival time the caller already knows.
    #[cfg(test)]
    pub(crate) fn observe_output_token_at(&mut self, delta: &str, at: Instant) {
        self.speed.output_token(delta, at);
    }

    /// The step's message ended: how long it generated is recorded for the
    /// speed its usage computes, and the live stream goes on to the
    /// message's own cell.
    pub(super) fn message_completed(&mut self, id: AgentMessageId) {
        self.message_completed_at(id, Instant::now());
    }

    /// The same, for a completion whose time the caller already knows.
    pub(crate) fn message_completed_at(&mut self, id: AgentMessageId, at: Instant) {
        self.speed.message_completed(at);
        if self.assistant_message == Some(id) {
            self.finish_message();
        }
    }

    /// The step's proposed plan ended: the same as its message's end.
    pub(super) fn plan_completed(&mut self, id: AgentMessageId) {
        self.speed.message_completed(Instant::now());
        self.completed_plan = Some(id);
        self.finish_plan();
    }

    /// The status line's thinking time, at the wall clock or at a test's
    /// own `now`.
    #[cfg(test)]
    pub(crate) fn thinking_duration_at(&self, now: Option<Instant>) -> Option<std::time::Duration> {
        let status = self.bottom_pane.status_widget()?;
        now.map_or_else(
            || status.thinking_duration(),
            |now| status.thinking_duration_at(now),
        )
    }

    /// A new turn begins: what an unfinished step left is not its clock.
    pub(super) fn reset_speed_clock(&mut self) {
        self.speed.reset();
    }

    /// Takes the speed the refreshed usage gives, to show when the item is
    /// configured.
    pub(super) fn update_token_speed(&mut self, usage: Option<(u64, u64)>) {
        if let Some(speed) = usage.and_then(|(total, last)| self.speed.usage(total, last)) {
            self.appearance.values_mut().token_speed = Some(speed);
        }
    }
}
