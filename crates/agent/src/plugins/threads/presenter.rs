//! Derive navigation only from the typed output of the thread plugin.
use hanafubuki_agent_app_server_protocol::threads::{ThreadMessage, ThreadReference, ThreadView};
use hanafubuki_agent_contracts::{
    structured_output, AgentThreadTarget, AgentToolDisplay, AgentToolPresenter,
};
use hanafubuki_agent_tool_contracts::{ToolOutput, ToolOutputContent};
use serde_json::Value;

pub(super) struct ThreadPresenter;

impl AgentToolPresenter for ThreadPresenter {
    fn tools(&self) -> &[&'static str] {
        &[
            "read_thread",
            "list_threads",
            "list_archived_threads",
            "send_message_to_thread",
            "wait_threads",
            "create_thread",
            "fork_thread",
            "set_thread_title",
            "set_thread_archived",
        ]
    }

    fn subject(&self, _: &str, arguments: &Value) -> Option<String> {
        let id = arguments.get("threadId")?.as_u64()?;
        let peer = arguments
            .get("peer")
            .and_then(Value::as_str)
            .unwrap_or("local");
        Some(format!("{peer} · thread {id}"))
    }

    fn display(&self, _tool: &str, _args: &Value, output: &ToolOutput) -> Option<AgentToolDisplay> {
        if output.is_error {
            return None;
        }
        let value = structured_output(output).cloned().or_else(|| {
            output.content.iter().find_map(|item| match item {
                ToolOutputContent::Text { text } => serde_json::from_str(text).ok(),
                _ => None,
            })
        })?;
        let mut details = vec![];
        let views: Vec<ThreadView> = if let Some(threads) = value.get("threads") {
            serde_json::from_value(threads.clone()).ok()?
        } else if let Some(thread) = value.get("thread") {
            let messages: Vec<ThreadMessage> =
                serde_json::from_value(value.get("messages")?.clone()).ok()?;
            for message in messages {
                details.push(match message {
                    ThreadMessage::User { text } => format!("User · {text}"),
                    ThreadMessage::Assistant { text } => format!("Assistant · {text}"),
                    ThreadMessage::Thread { origin, text } => format!(
                        "From {} · thread {} · {text}",
                        origin.node_id.as_deref().unwrap_or("local"),
                        origin.thread_id
                    ),
                });
            }
            vec![serde_json::from_value(thread.clone()).ok()?]
        } else {
            vec![serde_json::from_value(value.clone()).ok()?]
        };
        if views.is_empty() {
            return None;
        }
        if value.get("timedOut").and_then(Value::as_bool) == Some(true) {
            details.push("Wait timed out".into());
        }
        let targets = views
            .into_iter()
            .map(|view| {
                let address = view.address;
                let peer = address.peer.as_deref().unwrap_or("local");
                let mut label = format!("{peer} · thread {}", address.thread_id);
                if let Some(title) = view.title {
                    label.push_str(&format!(" · {title}"));
                }
                let mut status = vec![view.state.label().to_string()];
                let operation_id = view.receipt.map(|receipt| {
                    status.push(receipt.delivery.label().to_string());
                    receipt.operation_id
                });
                if let Some(outcome) = view.outcome {
                    status.push(outcome.label().to_string());
                }
                if let Some(answer) = view.answer {
                    details.push(format!("{label} · {answer}"));
                }
                if let Some(error) = view.delivery_error {
                    details.push(format!("{label} · {error}"));
                }
                AgentThreadTarget {
                    reference: ThreadReference {
                        node_id: address.node_id,
                        thread_id: address.thread_id,
                    }
                    .to_string(),
                    label,
                    operation_id,
                    status: status.join(" · "),
                }
            })
            .collect();
        Some(AgentToolDisplay::Threads { targets, details })
    }
}
