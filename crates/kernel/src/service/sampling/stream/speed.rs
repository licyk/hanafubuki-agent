//! Measures one sampling response's streamed generation: the tokens it
//! produced and the time from its first output to the provider's end of
//! stream, before tools run and before the response commits.

#[cfg(test)]
mod tests;

use hanafubuki_agent_model_api::{ModelEvent, ModelOutputItem, ModelReasoningTextKind, ModelUsage};
use std::collections::HashSet;
use std::time::Instant;

use hanafubuki_agent_contracts::estimate_tokens_with;

#[derive(Default)]
pub(super) struct GenerationSpeed {
    started: Option<Instant>,
    first_output_ms: Option<u64>,
    end_ms: Option<u64>,
    text_bytes: usize,
    summary_bytes: usize,
    raw_reasoning_bytes: usize,
    argument_bytes: usize,
    tool_overhead_bytes: usize,
    streamed_argument_items: HashSet<String>,
    streamed_text_items: HashSet<String>,
}

impl GenerationSpeed {
    pub(super) fn start() -> Self {
        Self {
            started: Some(Instant::now()),
            ..Self::default()
        }
    }

    pub(super) fn observe(&mut self, event: &ModelEvent, now: Instant) {
        let started = *self.started.get_or_insert(now);
        let ms =
            u64::try_from(now.saturating_duration_since(started).as_millis()).unwrap_or(u64::MAX);
        match event {
            ModelEvent::ReasoningDelta { kind, delta, .. } if !delta.is_empty() => {
                self.first_output_ms.get_or_insert(ms);
                match kind {
                    ModelReasoningTextKind::Summary => self.summary_bytes += delta.len(),
                    ModelReasoningTextKind::Raw => self.raw_reasoning_bytes += delta.len(),
                }
            }
            ModelEvent::AssistantTextDelta { delta, .. } if !delta.is_empty() => {
                if let ModelEvent::AssistantTextDelta { item_id, .. } = event {
                    self.streamed_text_items.insert(item_id.clone());
                }
                self.first_output_ms.get_or_insert(ms);
                self.text_bytes += delta.len();
            }
            ModelEvent::FreeformInputDelta { item_id, delta }
            | ModelEvent::ToolArgumentsDelta { item_id, delta } => {
                if !delta.is_empty() {
                    self.first_output_ms.get_or_insert(ms);
                    self.argument_bytes += delta.len();
                    self.streamed_argument_items.insert(item_id.clone());
                }
            }
            ModelEvent::OutputItemAdded {
                item: ModelOutputItem::ToolCall { call },
            } => {
                self.first_output_ms.get_or_insert(ms);
                self.tool_overhead_bytes += call.name.len();
            }
            ModelEvent::OutputItemCompleted {
                item: ModelOutputItem::ToolCall { call },
            } => {
                self.first_output_ms.get_or_insert(ms);
                if !self.streamed_argument_items.contains(&call.item_id) {
                    let args = match &call.arguments {
                        serde_json::Value::String(text) => text.len(),
                        other => serde_json::to_vec(other).map_or(0, |v| v.len()),
                    };
                    self.argument_bytes += args;
                }
            }
            ModelEvent::OutputItemCompleted {
                item: ModelOutputItem::AssistantMessage { item_id, text, .. },
            } if !text.is_empty() => {
                self.first_output_ms.get_or_insert(ms);
                if !self.streamed_text_items.contains(item_id) {
                    self.text_bytes += text.len();
                }
            }
            ModelEvent::ResponseCompleted { .. } | ModelEvent::ResponseIncomplete { .. } => {
                self.end_ms.get_or_insert(ms);
            }
            _ => {}
        }
    }

    /// `(generation_millis, response_output_tokens)` for `HistoryCommitted`.
    /// Provider-reported usage is the token count when given; otherwise the
    /// streamed output's estimated tokens stand in for it.
    pub(super) fn measured(
        &self,
        reported: Option<ModelUsage>,
        bytes_per_token: f64,
    ) -> (Option<u64>, Option<u64>) {
        let millis = self
            .first_output_ms
            .zip(self.end_ms)
            .and_then(|(first, end)| end.checked_sub(first))
            .filter(|ms| *ms > 0);
        if millis.is_none() {
            return (None, None);
        }
        let tokens = reported.map_or_else(
            || {
                let reasoning = self.summary_bytes.max(self.raw_reasoning_bytes);
                let bytes = self
                    .text_bytes
                    .saturating_add(reasoning)
                    .saturating_add(self.argument_bytes)
                    .saturating_add(self.tool_overhead_bytes);
                estimate_tokens_with(bytes, bytes_per_token)
            },
            |usage| usage.output_tokens,
        );
        (millis, (tokens > 0).then_some(tokens))
    }
}
