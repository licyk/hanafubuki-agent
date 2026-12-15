//! The authenticated origin, and the small durable part of a delivery.
//! An operation belongs to one source node and thread. The destination
//! is implicit in the session that owns this inbox.
use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::{AgentSessionId, AgentTurnId};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentThreadOrigin {
    /// None for a message within this runtime.
    pub node_id: Option<String>,
    pub thread_id: AgentSessionId,
    pub turn_id: AgentTurnId,
    pub call_id: String,
    pub operation_id: String,
}

impl AgentThreadOrigin {
    pub fn label(&self) -> String {
        let node = self.node_id.as_deref().unwrap_or("local");
        format!("Agent thread {} on {node}", self.thread_id)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentThreadReceipt {
    digest: [u8; 32],
    pub delivering: bool,
    /// None until the wake item and its turn commit together.
    pub turn_id: Option<AgentTurnId>,
}

impl AgentThreadReceipt {
    pub fn matches(&self, origin: &AgentThreadOrigin, text: &str) -> bool {
        self.digest == digest(origin, text)
    }
}

fn digest(origin: &AgentThreadOrigin, text: &str) -> [u8; 32] {
    let mut hash = Sha256::new();
    hash.update(origin.turn_id.value().to_be_bytes());
    hash.update((origin.call_id.len() as u64).to_be_bytes());
    hash.update(&origin.call_id);
    hash.update(text);
    hash.finalize().into()
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub(super) struct ThreadInbox(BTreeMap<String, AgentThreadReceipt>);

impl ThreadInbox {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn receipt(
        &self,
        node: Option<&str>,
        thread: AgentSessionId,
        operation: &str,
    ) -> Option<&AgentThreadReceipt> {
        self.0.get(&key(node, thread, operation))
    }

    pub fn receive(&mut self, origin: &AgentThreadOrigin, text: &str, delivering: bool) {
        self.0.insert(
            origin_key(origin),
            AgentThreadReceipt {
                digest: digest(origin, text),
                delivering,
                turn_id: None,
            },
        );
    }

    pub fn deliver(&mut self, origin: &AgentThreadOrigin, turn: AgentTurnId) {
        if let Some(receipt) = self.0.get_mut(&origin_key(origin)) {
            receipt.turn_id = Some(turn);
        }
    }
}

fn origin_key(origin: &AgentThreadOrigin) -> String {
    key(
        origin.node_id.as_deref(),
        origin.thread_id,
        &origin.operation_id,
    )
}

fn key(node: Option<&str>, thread: AgentSessionId, operation: &str) -> String {
    // Node IDs use a fixed hexadecimal alphabet. Local has no node.
    format!("{thread}:{}:{operation}", node.unwrap_or_default())
}

impl<'de> Deserialize<'de> for ThreadInbox {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let Value::Object(values) = Value::deserialize(deserializer)? else {
            log::warn!("agent thread receipts could not be read");
            return Ok(Self::default());
        };
        let mut inbox = Self::default();
        for (key, value) in values {
            if let Ok(receipt) = serde_json::from_value(value) {
                inbox.0.insert(key, receipt);
            } else {
                log::warn!("agent dropped an unreadable thread receipt");
            }
        }
        Ok(inbox)
    }
}
