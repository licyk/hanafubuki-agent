use super::*;
use hanafubuki_agent_contracts::ToolPresenterRegistry;
use std::time::{Duration, Instant};

#[derive(Default)]
pub(super) struct InputPreviews(HashMap<String, InputPreview>);

struct InputPreview {
    tool: String,
    call_id: String,
    text: String,
    last_sent: Option<Instant>,
}

impl InputPreviews {
    pub(super) fn observe(
        &mut self,
        event: &ModelEvent,
        plan: &AgentToolPlan,
        presenters: &ToolPresenterRegistry,
        argument_limit: usize,
    ) -> Option<AgentEventKind> {
        match event {
            ModelEvent::OutputItemAdded {
                item: ModelOutputItem::ToolCall { call },
            } if call.arguments.is_string() => {
                let tool = &plan.resolve_call(call).ok()?.model_spec.name;
                if presenters.streams_input(tool) {
                    self.0.insert(
                        call.item_id.clone(),
                        InputPreview {
                            tool: tool.clone(),
                            // A server may name the call only in its done
                            // event; the frames meanwhile go out without an id.
                            call_id: call.call_id.clone(),
                            text: String::new(),
                            last_sent: None,
                        },
                    );
                }
                None
            }
            ModelEvent::FreeformInputDelta { item_id, delta } => {
                let input = self.0.get_mut(item_id)?;
                if input.text.len().saturating_add(delta.len()) > argument_limit {
                    self.0.remove(item_id);
                    return None;
                }
                input.text.push_str(delta);
                if !delta.contains('\n')
                    || input
                        .last_sent
                        .is_some_and(|at| at.elapsed() < Duration::from_millis(500))
                {
                    return None;
                }
                input.last_sent = Some(Instant::now());
                input.event(presenters, &input.text)
            }
            ModelEvent::OutputItemCompleted {
                item: ModelOutputItem::ToolCall { call },
            } => {
                let mut input = self.0.remove(&call.item_id)?;
                let text = call.arguments.as_str()?;
                if text.len() > argument_limit {
                    return None;
                }
                // The done event carries the call's id as the kernel runs
                // it under; the final frame goes out under that one.
                input.call_id = call.call_id.clone();
                input.event(presenters, text)
            }
            _ => None,
        }
    }
}

impl InputPreview {
    fn event(&self, presenters: &ToolPresenterRegistry, text: &str) -> Option<AgentEventKind> {
        Some(AgentEventKind::ToolInputPreview {
            call_id: self.call_id.clone(),
            display: presenters.input_preview(&self.tool, text)?,
        })
    }
}
