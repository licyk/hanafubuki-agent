//! The proxy the Agent's HTTP clients use. A host supplies it
//! (`NetworkSettingsPort`); the standalone Agent reads it from its
//! configuration's `[network]` section.

use hanafubuki_agent_foundation::url_policy::{UrlPolicy, MAX_URL_BYTES};
use serde::{Deserialize, Serialize};

/// The proxy the Agent's web tools, MCP servers and OAuth reach the network
/// through. The standalone settings store the mode and address separately.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub enum AgentProxy {
    /// The operating system's proxy settings.
    #[default]
    System,
    /// No proxy.
    Disabled,
    /// This proxy URL.
    Explicit(String),
}

/// A proxy URL: one of the schemes the HTTP clients support, with a host and
/// optionally credentials, and nothing after the address.
const PROXY_URL: UrlPolicy = UrlPolicy {
    schemes: &["http", "https", "socks4", "socks4a", "socks5", "socks5h"],
    credentials: true,
    query: false,
    fragment: false,
    max_bytes: Some(MAX_URL_BYTES),
};

impl std::fmt::Debug for AgentProxy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::System => "System",
            Self::Disabled => "Disabled",
            Self::Explicit(_) => "Explicit(<redacted>)",
        })
    }
}

impl AgentProxy {
    /// A supported proxy URL, including optional credentials.
    pub fn manual(address: String) -> Result<Self, String> {
        validate_url(&address)?;
        Ok(Self::Explicit(address))
    }
}

impl TryFrom<String> for AgentProxy {
    type Error = String;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        match value.trim() {
            "system" => Ok(Self::System),
            "disabled" => Ok(Self::Disabled),
            url => Self::manual(url.to_string()),
        }
    }
}

impl From<AgentProxy> for String {
    fn from(proxy: AgentProxy) -> Self {
        match proxy {
            AgentProxy::System => "system".to_string(),
            AgentProxy::Disabled => "disabled".to_string(),
            AgentProxy::Explicit(url) => url,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProxyMode {
    #[default]
    System,
    Manual,
    Disabled,
}

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentNetworkSettings {
    pub proxy_mode: ProxyMode,
    pub proxy_url: Option<String>,
}

impl std::fmt::Debug for AgentNetworkSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AgentNetworkSettings")
            .field("proxy_mode", &self.proxy_mode)
            .field("has_url", &self.proxy_url.is_some())
            .finish()
    }
}

impl AgentNetworkSettings {
    pub fn proxy(&self) -> AgentProxy {
        match self.proxy_mode {
            ProxyMode::System => AgentProxy::System,
            ProxyMode::Disabled => AgentProxy::Disabled,
            ProxyMode::Manual => self
                .proxy_url
                .clone()
                .map(AgentProxy::Explicit)
                .unwrap_or(AgentProxy::Disabled),
        }
    }
}

pub(crate) fn validate_url(url: &str) -> Result<(), String> {
    PROXY_URL
        .parse(url)
        .map(drop)
        .map_err(|why| format!("the proxy {why}"))
}

/// Translate a legacy value within its own layer before applying precedence.
pub(crate) fn legacy_fields(
    value: &serde_json::Value,
) -> serde_json::Map<String, serde_json::Value> {
    use serde_json::{json, Map};
    let (mode, url) = match value.as_str().map(str::trim) {
        Some("system") => ("system", None),
        Some("disabled") => ("disabled", None),
        Some(url) if validate_url(url).is_ok() => ("manual", Some(serde_json::json!(url))),
        _ => return Map::from_iter([("proxyUrl".into(), value.clone())]),
    };
    let mut fields = Map::from_iter([("proxyMode".into(), json!(mode))]);
    if let Some(url) = url {
        fields.insert("proxyUrl".into(), url);
    }
    fields
}

pub fn normalize_layer(table: &mut serde_json::Map<String, serde_json::Value>) {
    let Some(network) = table.get_mut("network").and_then(|v| v.as_object_mut()) else {
        return;
    };
    if let Some(old) = network.remove("proxy") {
        for (key, value) in legacy_fields(&old) {
            network.entry(key).or_insert(value);
        }
    }
}

impl From<AgentProxy> for hanafubuki_agent_foundation::proxy::HttpProxy {
    fn from(proxy: AgentProxy) -> Self {
        match proxy {
            AgentProxy::System => Self::System,
            AgentProxy::Disabled => Self::Disabled,
            AgentProxy::Explicit(address) => Self::Explicit(address),
        }
    }
}
