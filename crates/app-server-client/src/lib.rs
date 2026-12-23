//! Client for the Agent app-server over WebSocket, local sockets or memory channels.

mod channel;
mod config;
mod connection;
mod driven;
mod endpoint;
mod event;
mod frames;
pub use frames::CarrierMessage;
mod framing;
mod protocol;
mod question;
mod service;
mod tunnel;

pub use config::{
    RemoteConfig, RemoteMode, RemoteServer, TunnelConfig, DEFAULT_TUNNEL_REMOTE_PORT,
    REMOTE_CONFIG_KEYS, SERVERS_KEY, TOKEN_ENVIRONMENT,
};
pub use event::{
    ApprovalDecider, ApprovalDecision, ApprovalRequest, DecisionFuture, PromptReceipt, RejectAll,
    RemoteConnection, RemoteEvent, ServerInfo,
};
pub use protocol::JsonRpcError;
pub use question::{AnswerFuture, DismissAll, QuestionAnswerer, QuestionOutcome, QuestionRequest};
pub use service::{RemoteAgentService, ThreadCallError, ThreadClient, ThreadConnection};
pub use tunnel::{TunnelPhase, TunnelState};

/// The loopback listener on the machine running the client browser.
pub use hanafubuki_agent_foundation::oauth_callback::BrowserCallback;
