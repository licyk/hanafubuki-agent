//! Read models for configuration displayed by a client.
use serde::{Deserialize, Serialize};
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientSettings<P> {
    pub permission_mode: P,
    pub memory_enabled: bool,
    pub models_dev: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderRegistryView<P, M, O> {
    pub revision: u64,
    pub default_provider_id: Option<String>,
    pub model_policy: P,
    pub providers: Vec<ProviderView<M, O>>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderView<M, O> {
    pub id: String,
    pub display_name: String,
    pub enabled: bool,
    pub protocol: M,
    pub base_url: String,
    pub token_configured: bool,
    pub request_header_names: Vec<String>,
    pub models: std::collections::BTreeMap<String, O>,
}

/// Identifies one declared secret. A record belongs to its collection; a section has none.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct SecretField {
    pub group: String,
    #[serde(default)]
    pub record: Option<String>,
    pub key: String,
}
