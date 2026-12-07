//! Where the interface's calls go: the Agent on this machine, or one driven
//! over the app-server protocol on another.
//!
//! The bridge drives one session at a time, and each call it makes on that
//! session is a method here. [`Local`] passes it to the facade unchanged; the
//! remote backend sends the same intent as the protocol's method, so the
//! interface reads and writes a peer's Agent as it does its own.
//!
//! The calls are added as their callers move: a method exists here only once
//! the bridge makes it, so the trait never describes a path that is not yet
//! taken.

mod local;

pub(crate) use local::Local;

use std::future::Future;
use std::pin::Pin;

use hanafubuki_agent::{
    AgentGeneration, AgentSessionId, AgentTurnId, AgentUserInputAnswer, AgentUserInputRequestId,
    ApprovalRequestId, ApprovalUserDecision,
};

/// A future the backend returns, boxed so the trait stays object-safe: the
/// interface holds one `Arc<dyn AgentBackend>`.
pub(crate) type BackendFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, String>> + Send + 'a>>;

/// What the interface asks of whichever Agent it drives.
pub(crate) trait AgentBackend: Send + Sync {
    /// Answers an approval the turn asked for.
    fn resolve_approval(
        &self,
        session_id: AgentSessionId,
        turn_id: AgentTurnId,
        generation: AgentGeneration,
        request_id: ApprovalRequestId,
        decision: ApprovalUserDecision,
    ) -> BackendFuture<'_, ()>;

    /// Answers a question the turn put to a person.
    fn resolve_user_input(
        &self,
        session_id: AgentSessionId,
        turn_id: AgentTurnId,
        generation: AgentGeneration,
        request_id: AgentUserInputRequestId,
        answers: Vec<AgentUserInputAnswer>,
    ) -> BackendFuture<'_, ()>;
}
