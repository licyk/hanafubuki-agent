use super::{ChatWidget, TurnUpdate};
use crate::agent_bridge::ReplayedItem;

pub(super) fn replayed_assistant(text: &str) -> ReplayedItem {
    ReplayedItem::Assistant {
        text: text.into(),
        turn: None,
        message_id: Some(hanafubuki_agent_session_types::AgentMessageId::new(1)),
        phase: None,
    }
}

pub(super) fn reasoning_id(id: u64) -> hanafubuki_agent::AgentReasoningId {
    hanafubuki_agent::AgentReasoningId::new(id)
}

pub(super) fn think(chat: &mut ChatWidget, id: u64, text: &str, duration_millis: u64) {
    let reasoning_id = reasoning_id(id);
    chat.handle_turn_update(TurnUpdate::ReasoningStarted(reasoning_id));
    chat.handle_turn_update(TurnUpdate::ReasoningDelta {
        reasoning_id,
        delta: text.to_string(),
    });
    chat.handle_turn_update(TurnUpdate::ReasoningCompleted {
        reasoning_id,
        duration_millis,
    });
}
