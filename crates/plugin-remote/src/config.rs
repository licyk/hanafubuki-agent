//! The `remote` row's configuration (`[pluginOptions.remote]`, or the
//! `RemoteConfig` a host composes directly).

use serde::Deserialize;

/// The environment variable the token falls back to when the configuration
/// leaves it out, so a deployment need not write a credential to a file.
pub const TOKEN_ENVIRONMENT: &str = "HANAFUBUKI_REMOTE_TOKEN";

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RemoteConfig {
    /// The peer's WebSocket endpoint, `ws://host:port/path`.
    pub url: String,
    /// The query parameter's value; `None` reads [`TOKEN_ENVIRONMENT`].
    pub token: Option<String>,
    /// The working directory the peer's runtime opens in.
    pub cwd: String,
    /// The provider and model the peer's runtime serves.
    pub provider: String,
    pub model: String,
    /// Whether the peer may ask this client to decide an approval. Off, the
    /// peer is told it may not, and any it sends anyway is refused.
    pub approval_requests: bool,
    /// The reasoning effort and output limit the peer is asked to run with.
    pub reasoning_effort: Option<String>,
    pub max_tokens: Option<u64>,
    /// Whether the peer may ask a person a question.
    pub user_questions: bool,
    /// How long a request waits for its response before it fails.
    pub request_timeout_seconds: u64,
    /// How long to wait before reconnecting after the connection drops.
    pub reconnect_delay_seconds: u64,
}

impl Default for RemoteConfig {
    fn default() -> Self {
        Self {
            url: String::new(),
            token: None,
            cwd: String::new(),
            provider: String::new(),
            model: String::new(),
            approval_requests: true,
            reasoning_effort: None,
            max_tokens: None,
            user_questions: false,
            request_timeout_seconds: 60,
            reconnect_delay_seconds: 2,
        }
    }
}

impl RemoteConfig {
    /// The token the endpoint is opened with: the configured one, else the
    /// environment's; empty when neither names one.
    pub(crate) fn resolved_token(&self) -> String {
        self.token
            .clone()
            .or_else(|| std::env::var(TOKEN_ENVIRONMENT).ok())
            .unwrap_or_default()
    }
}
