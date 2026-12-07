//! What a subscriber sees: the peer's notifications, one variant per method
//! this plugin carries, with `session.event` bound to its session so a
//! subscriber that follows one session need not filter.

use serde_json::Value;

pub use hanafubuki_agent_app_server_protocol::payload::ApprovalDecision;

/// A notification from the server.
#[derive(Clone, Debug, PartialEq)]
pub enum RemoteEvent {
    /// `session.event`: the Agent reported something in `session_id`. Every
    /// event of every session this connection drives is reported, so a
    /// subscriber that follows one filters by [`Self::session_id`].
    SessionEvent { session_id: String, event: Value },
    /// `session.status`: whether the session is working.
    SessionStatus { session_id: String, status: Value },
    /// `server.shutdown`: the server is stopping, and says why.
    ServerShutdown { reason: Option<String> },
    /// `fs.changed`: a watched document changed, under the id the client
    /// gave that watch.
    FsChanged {
        watch_id: String,
        changed_paths: Vec<String>,
    },
    /// The connection is gone. Nothing will arrive on it until the worker
    /// reconnects, and a caller that was waiting on a turn has to be told:
    /// the turn itself is still running on the peer.
    ConnectionLost { reason: String },
}

impl RemoteEvent {
    /// The session this event belongs to, when it names one.
    pub fn session_id(&self) -> Option<&str> {
        match self {
            Self::SessionEvent { session_id, .. } | Self::SessionStatus { session_id, .. } => {
                Some(session_id)
            }
            Self::ServerShutdown { .. } | Self::FsChanged { .. } | Self::ConnectionLost { .. } => {
                None
            }
        }
    }
}

/// The receipt of an accepted prompt: the peer queued it and named the
/// message. It says nothing about the turn's outcome, which arrives as
/// [`RemoteEvent`]s.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PromptReceipt {
    pub session_id: String,
    pub turn_id: String,
    pub generation: u64,
}

/// What the peer said it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ServerInfo {
    pub name: String,
    pub version: String,
}

/// What a connected client is: the peer it reached.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteConnection {
    pub server: ServerInfo,
    pub url: String,
}

/// Decides an approval the peer asks for. The plugin calls it with the
/// request and answers with one of the three decisions the server accepts.
pub trait ApprovalDecider: Send + Sync {
    /// The outcome for `request`. Called from the connection's read loop, so
    /// it must not block for long; the peer waits for the answer.
    fn decide(&self, request: &ApprovalRequest) -> ApprovalDecision;
}

/// An approval the server asked for: what is being approved, and which turn
/// is waiting on it.
#[derive(Clone, Debug, PartialEq)]
pub struct ApprovalRequest {
    pub session_id: String,
    pub turn_id: String,
    pub generation: u64,
    pub request_id: String,
    /// What is being approved, as the Agent described it.
    pub action: Value,
    pub offers_allow_for_session: bool,
}

/// Refuses every approval. A client with no decider composes this, so an
/// unattended one never grants an operation by omission.
#[derive(Debug, Default)]
pub struct RejectAll;

impl ApprovalDecider for RejectAll {
    fn decide(&self, _request: &ApprovalRequest) -> ApprovalDecision {
        ApprovalDecision::Deny
    }
}
