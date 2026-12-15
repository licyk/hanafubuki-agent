#[cfg(test)]
mod tests;

mod contracts;
mod managed;
pub use managed::{AgentManagedProvider, AgentManagedProviderStatus, AgentProviderBinding};
mod registry;
mod resolution;
mod selection;

pub use contracts::{
    AgentListedModel, AgentModelPolicyWriteRequest, AgentProviderDeleteRequest, AgentProviderDraft,
    AgentProviderEnabledRequest, AgentProviderModelCatalogRequest, AgentProviderModelCatalogResult,
    AgentProviderRegistrySnapshot, AgentProviderWriteRequest, AgentSessionModelSelectionRequest,
    AgentSessionReasoningEffortRequest,
};
pub(crate) use contracts::{ResolvedAgentProvider, ResolvedModelPolicy};
#[cfg(test)]
use resolution::resolve_model_policy;
pub(crate) use resolution::{
    configured_model_facts, model_address, resolve_provider_definition, resolve_session_provider,
    resolve_settings_provider,
};
