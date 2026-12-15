//! Public projections shared by the thread tools and the restricted peer
//! connection. No session snapshots, tool results, model state or keys.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ThreadState {
    Running,
    WaitingForApproval,
    WaitingForUser,
    Idle,
    Paused,
    Plan,
    Deferred,
    WakeDisabled,
    Archived,
    HeldElsewhere,
    Unknown,
    Offline,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Delivery {
    Queued,
    Delivering,
    Consumed,
    Unconfirmed,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ThreadOutcome {
    Running,
    Completed,
    Failed,
    Interrupted,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadReceipt {
    pub operation_id: String,
    pub delivery: Delivery,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<u64>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadAddress {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peer: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node_id: Option<String>,
    pub thread_id: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadView {
    #[serde(flatten)]
    pub address: ThreadAddress,
    pub state: ThreadState,
    pub cursor: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub receipt: Option<ThreadReceipt>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<ThreadOutcome>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<String>,
    /// A created session survives a failed first message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivery_error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadList {
    pub threads: Vec<ThreadView>,
    pub next_cursor: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MessageOrigin {
    pub node_id: Option<String>,
    pub thread_id: u64,
    pub operation_id: String,
    pub queued_at: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "role", rename_all = "snake_case")]
pub enum ThreadMessage {
    User { text: String },
    Assistant { text: String },
    Thread { origin: MessageOrigin, text: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadPage {
    pub thread: ThreadView,
    pub messages: Vec<ThreadMessage>,
    pub older_cursor: Option<String>,
    pub through_revision: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadListQuery {
    #[serde(default)]
    pub archived: bool,
    pub page_size: usize,
    pub cursor: Option<String>,
    pub search: Option<String>,
    pub cwd: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadReadQuery {
    pub thread_id: u64,
    pub page_size: usize,
    pub cursor: Option<String>,
    pub through_revision: Option<u64>,
}

/// A single node handles only its own thread IDs. An alias or a URL is
/// never sent to the receiving service as a forwarding instruction.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WaitTarget {
    pub thread_id: u64,
    pub after_cursor: Option<String>,
    pub operation_id: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadWait {
    pub threads: Vec<ThreadView>,
    pub timed_out: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(
    tag = "action",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum ThreadChange {
    Send {
        thread_id: u64,
        prompt: String,
    },
    Create {
        prompt: String,
        workspace: Option<String>,
    },
    Fork {
        thread_id: u64,
    },
    Rename {
        thread_id: u64,
        title: String,
    },
    Archive {
        thread_id: u64,
        archived: bool,
    },
}

impl ThreadChange {
    pub fn target(&self) -> Option<u64> {
        match self {
            Self::Create { .. } => None,
            Self::Send { thread_id, .. }
            | Self::Fork { thread_id }
            | Self::Rename { thread_id, .. }
            | Self::Archive { thread_id, .. } => Some(*thread_id),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadPreview {
    pub title: Option<String>,
    pub workspaces: Vec<String>,
    /// Binds the recipient's exact workspace and, for administration,
    /// the head revision. Never authorize a write using the title alone.
    pub stamp: String,
}
