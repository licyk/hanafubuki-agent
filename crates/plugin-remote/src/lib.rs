//! Drives a deepseek-harness agent from a host application, over the SDK's
//! newline-delimited JSON-RPC on a WebSocket.
//!
//! The `remote` row provides [`RemoteAgentService`] (ctx key `remoteAgent`):
//! a host connects to a peer, queues prompts into its sessions, follows the
//! events it reports, decides the approvals it asks for and answers the
//! questions it puts to a person. Unary calls are requests, the peer's
//! reports are notifications, and an approval or a question is a request
//! from the peer, answered once. A connection dropped is retried by the
//! row's scoped worker until the row stops; a prompt already queued is not
//! replayed, since the peer's receipt is not a turn's outcome.
//!
//! The peer is reached in one of three modes: `direct` connects to `url`,
//! `relay` connects to a relay at `url` that forwards to the peer, and
//! `tunnel` runs its own `ssh -N -L` forward and connects through it. The
//! modes differ only in the endpoint; the connection is the same one.

mod channel;
mod config;
mod connection;
mod driven;
mod event;
mod frames;
pub use frames::CarrierMessage;
mod framing;
mod plugin;
mod protocol;
mod question;
mod service;
mod tool;
mod tunnel;

pub use config::{
    RemoteConfig, RemoteMode, TunnelConfig, DEFAULT_TUNNEL_REMOTE_PORT, REMOTE_CONFIG_KEYS,
    TOKEN_ENVIRONMENT,
};
pub use event::{
    ApprovalDecider, ApprovalDecision, ApprovalRequest, DecisionFuture, PromptReceipt, RejectAll,
    RemoteConnection, RemoteEvent, ServerInfo,
};
pub use plugin::{remote_plugin, remote_plugin_rejecting, REMOTE_PLUGIN};
pub use question::{AnswerFuture, DismissAll, QuestionAnswerer, QuestionOutcome, QuestionRequest};
pub use service::{RemoteAgentService, REMOTE_AGENT_SERVICE};
pub use tunnel::{TunnelPhase, TunnelState};
