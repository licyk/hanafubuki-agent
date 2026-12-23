//! Exposes a configured app-server connection through the Agent plugin registry.

mod plugin;
mod tool;

pub use hanafubuki_agent_app_server_client::{
    AnswerFuture, DismissAll, QuestionAnswerer, QuestionOutcome, QuestionRequest,
};
pub use hanafubuki_agent_app_server_client::{
    ApprovalDecider, ApprovalDecision, ApprovalRequest, DecisionFuture, PromptReceipt, RejectAll,
    RemoteConnection, RemoteEvent, ServerInfo,
};
pub use hanafubuki_agent_app_server_client::{CarrierMessage, RemoteAgentService};
pub use hanafubuki_agent_app_server_client::{
    RemoteConfig, RemoteMode, RemoteServer, TunnelConfig, DEFAULT_TUNNEL_REMOTE_PORT,
    REMOTE_CONFIG_KEYS, SERVERS_KEY, TOKEN_ENVIRONMENT,
};
pub use hanafubuki_agent_app_server_client::{TunnelPhase, TunnelState};
pub use plugin::{remote_plugin, remote_plugin_rejecting, REMOTE_AGENT_SERVICE, REMOTE_PLUGIN};
