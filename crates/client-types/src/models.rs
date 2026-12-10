use hanafubuki_agent_model_api::ModelCatalogEntry;
use hanafubuki_agent_model_api::ModelMetadata;
use serde::Deserialize;
use serde::Serialize;

/// A model of a Provider's listing, with what is known of it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentListedModel {
    /// What the listing reported, as it reported it.
    #[serde(flatten)]
    pub entry: ModelCatalogEntry,
    /// Its resolved facts, each with its source: what `model_metadata`
    /// gives, with this listing as what was reported.
    pub metadata: ModelMetadata,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentProviderModelCatalogResult {
    pub provider_id: String,
    pub display_name: String,
    pub models: Vec<AgentListedModel>,
    pub error: Option<String>,
}
