//! What a subscriber sees: the peer's notifications, one variant per method
//! this plugin carries, with `session.event` bound to its session so a
//! subscriber that follows one session need not filter.

use serde_json::Value;

pub use crate::protocol::ApprovalOutcome;

/// A notification from the peer.
#[derive(Clone, Debug, PartialEq)]
pub enum RemoteEvent {
    /// `session.event`: the runtime reported something in `session_id`. The
    /// runtime reports every session it serves, not only this client's.
    SessionEvent { session_id: String, event: Value },
    /// `session.status`: a whole-agent `running`/`idle` transition.
    SessionStatus { session_id: String, status: Value },
    /// `session.query.completed`: a query this client asked for finished.
    QueryCompleted {
        session_id: String,
        command_id: Option<String>,
        final_response: Option<Value>,
        finish_reason: Option<String>,
    },
    /// `subagent.started` / `subagent.finished`.
    Subagent {
        session_id: String,
        started: bool,
        subagent_id: Option<String>,
    },
    /// `user-question.cancelled`: the peer withdrew a question, so a UI must
    /// close it and nothing may answer it any more.
    UserQuestionCancelled {
        request_id: String,
        session_id: Option<String>,
    },
}

impl RemoteEvent {
    /// The session this event belongs to, when it names one.
    pub fn session_id(&self) -> Option<&str> {
        match self {
            Self::SessionEvent { session_id, .. }
            | Self::SessionStatus { session_id, .. }
            | Self::QueryCompleted { session_id, .. }
            | Self::Subagent { session_id, .. } => Some(session_id),
            Self::UserQuestionCancelled { session_id, .. } => session_id.as_deref(),
        }
    }
}

/// The receipt of an accepted prompt: the peer queued it and named the
/// message. It says nothing about the turn's outcome, which arrives as
/// [`RemoteEvent`]s.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PromptReceipt {
    pub session_id: String,
    pub message_id: String,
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
/// request and answers with one of the three outcomes the peer accepts.
pub trait ApprovalDecider: Send + Sync {
    /// The outcome for `request`. Called from the connection's read loop, so
    /// it must not block for long; the peer waits for the answer.
    fn decide(&self, request: &ApprovalRequest) -> ApprovalOutcome;
}

/// An approval the peer asked for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApprovalRequest {
    pub session_id: String,
    pub tool_name: String,
    pub call_id: Option<String>,
    pub reason: Option<String>,
}

/// Refuses every approval. A client with no decider composes this, so an
/// unattended one never grants an operation by omission.
#[derive(Debug, Default)]
pub struct RejectAll;

impl ApprovalDecider for RejectAll {
    fn decide(&self, _request: &ApprovalRequest) -> ApprovalOutcome {
        ApprovalOutcome::Rejected
    }
}
