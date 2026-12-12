//! What the person sent in the Agent's sessions, read for the composer's
//! history navigation (Up/Down) and search (Ctrl+R) on a blocking thread of
//! the Agent's runtime. A reply always comes, empty when the read failed or
//! never ran, so navigation or search waiting for it ends.

use hanafubuki_agent_session_types::RECENT_USER_MESSAGES_MAX;

use super::AgentBridge;
use crate::app_event::{AppEvent, AppEventSender};
use crate::user_message::UserMessage;
use hanafubuki_agent_session_types::AgentRecentInput;

impl AgentBridge {
    pub(crate) fn read_recent_messages(&self) {
        let backend = self.backend.clone();
        let mut reply = MessagesReply {
            app_event_tx: self.app_event_tx.clone(),
            messages: Vec::new(),
        };
        // A runtime that has shut down drops the closure, and the reply
        // with it.
        drop(self.io.handle().spawn(async move {
            if let Ok(messages) = backend
                .recent_messages(RECENT_USER_MESSAGES_MAX, None)
                .await
            {
                reply.read(messages);
            }
        }));
    }
}

/// Sent when dropped: after the read, or in place of one.
struct MessagesReply {
    app_event_tx: AppEventSender,
    messages: Vec<UserMessage>,
}

impl MessagesReply {
    fn read(&mut self, messages: Vec<AgentRecentInput>) {
        self.messages = messages
            .into_iter()
            .map(|input| match input {
                AgentRecentInput::Message { text } => UserMessage::stored(&text),
                AgentRecentInput::Shell { command } => UserMessage::shell(&command),
            })
            .collect();
    }
}

impl Drop for MessagesReply {
    fn drop(&mut self) {
        self.app_event_tx
            .send(AppEvent::RecentMessagesRead(std::mem::take(
                &mut self.messages,
            )));
    }
}

// Earlier daemons return plain strings. An unfamiliar record can supply
// text for editing but never authorize a shell command.
pub(super) fn decode_recent(value: serde_json::Value) -> Vec<AgentRecentInput> {
    let serde_json::Value::Array(entries) = value else {
        return Vec::new();
    };
    entries
        .into_iter()
        .filter_map(|value| {
            if let serde_json::Value::String(text) = value {
                return Some(AgentRecentInput::Message { text });
            }
            if value.get("type").and_then(|v| v.as_str()) == Some("shell") {
                if let Some(command) = value.get("command").and_then(|v| v.as_str()) {
                    return Some(AgentRecentInput::Shell {
                        command: command.into(),
                    });
                }
            }
            value
                .get("text")?
                .as_str()
                .map(|text| AgentRecentInput::Message { text: text.into() })
        })
        .collect()
}

#[cfg(test)]
mod tests;
