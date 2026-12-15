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

impl ThreadState {
    pub fn label(self) -> &'static str {
        match self {
            Self::Running => "Running",
            Self::WaitingForApproval => "Waiting for target approval",
            Self::WaitingForUser => "Waiting for target input",
            Self::Idle => "Idle",
            Self::Paused => "Paused",
            Self::Plan => "Plan mode",
            Self::Deferred => "Wake deferred",
            Self::WakeDisabled => "Wake disabled",
            Self::Archived => "Archived",
            Self::HeldElsewhere => "Open in another Agent",
            Self::Unknown => "Status unavailable",
            Self::Offline => "Offline",
        }
    }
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

impl Delivery {
    pub fn label(self) -> &'static str {
        match self {
            Self::Queued => "Queued",
            Self::Delivering => "Delivering",
            Self::Consumed => "Consumed",
            Self::Unconfirmed => "Delivery unconfirmed",
            Self::Unknown => "Receipt unknown",
        }
    }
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

impl ThreadOutcome {
    pub fn label(self) -> &'static str {
        match self {
            Self::Running => "In progress",
            Self::Completed => "Completed",
            Self::Failed => "Failed",
            Self::Interrupted => "Interrupted",
            Self::Unknown => "Outcome unknown",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadReceipt {
    pub operation_id: String,
    pub delivery: Delivery,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_id: Option<u64>,
}

/// Durable reference. A local alias can be renamed or reused, so it is
/// intentionally not part of a link.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadReference {
    pub node_id: Option<String>,
    pub thread_id: u64,
}

impl std::fmt::Display for ThreadReference {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str("thread://")?;
        if let Some(node) = &self.node_id {
            write!(out, "{node}/")?;
        }
        write!(out, "{}", self.thread_id)
    }
}

impl std::str::FromStr for ThreadReference {
    type Err = &'static str;
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let path = value
            .strip_prefix("thread://")
            .ok_or("Expected a thread reference")?;
        let (node_id, id) = match path.split_once('/') {
            Some((node, id)) if node.len() == 32 && node.bytes().all(|c| c.is_ascii_hexdigit()) => {
                (Some(node.to_string()), id)
            }
            Some(_) => return Err("Expected a stable thread node ID"),
            None => (None, path),
        };
        let thread_id = id
            .parse::<u64>()
            .ok()
            .filter(|v| *v > 0)
            .ok_or("Expected a positive thread ID")?;
        Ok(Self { node_id, thread_id })
    }
}

/// Trusted host views use these two requests on a management connection.
/// Neither is part of the restricted listener's method set.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadProgressParams {
    pub source_thread_id: u64,
    pub target: ThreadReference,
    pub operation_id: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadSearchParams {
    pub source_thread_id: u64,
    pub peer: String,
    pub search: String,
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

/// Negotiated separately from the app-server version. An ordinary server
/// without this capability is never used to deliver a thread operation.
pub const THREAD_PROTOCOL_VERSION: u32 = 1;

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default, rename_all = "camelCase")]
pub struct ThreadRights {
    pub list: bool,
    pub read: bool,
    pub wait: bool,
    pub send: bool,
    pub create: bool,
    pub fork: bool,
    pub rename: bool,
    pub archive: bool,
}

impl ThreadRights {
    pub fn allows(&self, method: &str) -> bool {
        use crate::method;
        match method {
            method::METHOD_THREAD_LIST => self.list,
            method::METHOD_THREAD_READ => self.read,
            method::METHOD_THREAD_SEND | method::METHOD_THREAD_RECEIPT => self.send,
            method::METHOD_THREAD_WAIT => self.wait,
            method::METHOD_THREAD_CREATE => self.create,
            method::METHOD_THREAD_FORK => self.fork,
            method::METHOD_THREAD_RENAME => self.rename,
            method::METHOD_THREAD_ARCHIVE => self.archive,
            _ => false,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ThreadHandshake {
    pub version: u32,
    pub node_id: String,
    pub instance_id: String,
    pub permissions: ThreadRights,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadInitialized {
    pub protocol_version: u32,
    pub server_info: crate::payload::ServerInfo,
    pub threads: ThreadHandshake,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadCall {
    pub source_thread_id: u64,
    #[serde(flatten)]
    pub request: ThreadRequest,
}

/// The server derives the source node from the authenticated grant. No
/// request names a second hop or selects a different grant.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum ThreadRequest {
    List(ThreadListQuery),
    Read(ThreadReadQuery),
    Receipt {
        thread_id: u64,
        operation_id: String,
    },
    Wait {
        targets: Vec<WaitTarget>,
        timeout_ms: u64,
    },
    Change {
        change: ThreadChange,
        commit: Option<ThreadCommit>,
    },
}

/// Omit this part to preview a write. A commit must refer to that exact
/// preview and to the approved source operation.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThreadCommit {
    pub stamp: String,
    pub turn_id: u64,
    pub call_id: String,
    pub operation_id: String,
}

impl ThreadRequest {
    pub fn method(&self) -> &'static str {
        use crate::method;
        match self {
            Self::List(_) => method::METHOD_THREAD_LIST,
            Self::Read(_) => method::METHOD_THREAD_READ,
            Self::Receipt { .. } => method::METHOD_THREAD_RECEIPT,
            Self::Wait { .. } => method::METHOD_THREAD_WAIT,
            Self::Change { change, .. } => match change {
                ThreadChange::Send { .. } => method::METHOD_THREAD_SEND,
                ThreadChange::Create { .. } => method::METHOD_THREAD_CREATE,
                ThreadChange::Fork { .. } => method::METHOD_THREAD_FORK,
                ThreadChange::Rename { .. } => method::METHOD_THREAD_RENAME,
                ThreadChange::Archive { .. } => method::METHOD_THREAD_ARCHIVE,
            },
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "type", content = "value")]
pub enum ThreadReply {
    List(ThreadList),
    Read(ThreadPage),
    Receipt(Option<ThreadReceipt>),
    Wait(ThreadWait),
    Preview(ThreadPreview),
    Changed(ThreadView),
}
