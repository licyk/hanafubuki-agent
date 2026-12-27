//! The model Provider registry: where models come from, with their
//! credentials, and the one policy every Provider's model runs under.

use hanafubuki_agent_foundation::agent_settings::parse_model_request_header;
use hanafubuki_agent_foundation::url_policy::{UrlPolicy, UrlRejection};

mod decode;
mod models;

pub(crate) use decode::decode_registry;
pub use models::{AgentModelImageInput, AgentModelOverrideSettings, AgentModelToolEncoding};

pub const MAX_AGENT_PROVIDER_HEADERS: usize = 32;
pub const MAX_AGENT_PROVIDER_CREDENTIAL_BYTES: usize = 64 * 1024;

pub use hanafubuki_agent_settings_types::{
    AgentContributionSource, AgentImageInputPolicy, AgentInputCapabilitiesSettings,
    AgentModelPolicySettings, AgentModelProtocol, AgentProviderHeaderSettings,
    AgentProviderRegistrySettings, AgentProviderSettings, AgentRemoteCompactionCapability,
    AgentTurnBudgetSettings, DEFAULT_AGENT_AUTO_COMPACT_THRESHOLD_PERCENT,
};

pub const MAX_AGENT_PENDING_INPUT_ITEMS: usize = 1_024;
pub const MAX_AGENT_IDLE_TIMEOUT_SECONDS: u64 = 24 * 60 * 60;

pub fn validate_agent_provider_registry(
    registry: &AgentProviderRegistrySettings,
) -> Result<(), String> {
    validate_agent_model_policy(&registry.model_policy)?;
    let mut provider_ids = std::collections::BTreeSet::new();
    let mut sources = std::collections::BTreeSet::new();
    for provider in &registry.providers {
        validate_agent_provider(provider)?;
        if let Some(source) = &provider.managed_by {
            if !sources.insert(source) {
                return Err("agentProviders contains a duplicate Provider source".into());
            }
        }
        if !provider_ids.insert(provider.id.as_str()) {
            return Err("agentProviders contains a duplicate Provider id".to_string());
        }
    }
    if let Some(default_provider_id) = registry.default_provider_id.as_deref() {
        let Some(provider) = registry
            .providers
            .iter()
            .find(|provider| provider.id == default_provider_id)
        else {
            return Err("agentProviders.defaultProviderId does not exist".to_string());
        };
        if !provider.enabled {
            return Err(
                "agentProviders.defaultProviderId must reference an enabled Provider".into(),
            );
        }
    }
    Ok(())
}

pub fn validate_agent_provider(provider: &AgentProviderSettings) -> Result<(), String> {
    validate_stable_id("agentProviders.providers[].id", &provider.id)?;
    if let Some(source) = &provider.managed_by {
        if source.owner.trim().is_empty() || source.id.trim().is_empty() {
            return Err("a managed Provider needs its owner and source id".into());
        }
    }
    let display_name = provider.display_name.trim();
    if display_name.is_empty() || display_name.len() > 128 {
        return Err(
            "agentProviders.providers[].displayName must contain 1 to 128 bytes".to_string(),
        );
    }
    if let Some(api_token) = provider.api_token.as_deref() {
        validate_agent_provider_credential("apiToken", api_token)?;
    }
    if provider.request_headers.len() > MAX_AGENT_PROVIDER_HEADERS {
        return Err(format!(
            "agentProviders requestHeaders must contain at most {MAX_AGENT_PROVIDER_HEADERS} entries"
        ));
    }
    let mut header_names = std::collections::BTreeSet::new();
    for header in &provider.request_headers {
        let normalized_name = header.name.to_ascii_lowercase();
        if !header_names.insert(normalized_name) {
            return Err("agentProviders contains a duplicate request header name".to_string());
        }
        validate_agent_provider_credential("requestHeaders[].value", &header.value)?;
        // The stored value is the one that will be sent, so validate the real
        // pair rather than a placeholder, by the rule the transport applies.
        parse_model_request_header(&header.name, &header.value)
            .map_err(|message| format!("invalid model request: {message}"))?;
    }
    validate_agent_provider_base_url(&provider.base_url)
}

/// Bound the shared model policy.
///
/// Protocol support is deliberately not checked here: the policy is global, so
/// a value only Responses understands stays configured while an Anthropic
/// Provider is active and is narrowed by the Agent kernel for each session
/// on another protocol.
pub fn validate_agent_model_policy(policy: &AgentModelPolicySettings) -> Result<(), String> {
    if policy.model.len() > 256 || (!policy.model.is_empty() && policy.model.trim().is_empty()) {
        return Err(
            "agentProviders.modelPolicy.model must be empty or contain 1 to 256 bytes".to_string(),
        );
    }
    if policy.context_window_tokens == Some(0) {
        return Err("agentProviders.modelPolicy.contextWindowTokens must be positive".to_string());
    }
    if policy
        .auto_compact_threshold_percent
        .is_some_and(|percent| !(1..=100).contains(&percent))
    {
        return Err(
            "agentProviders.modelPolicy.autoCompactThresholdPercent must be between 1 and 100"
                .to_string(),
        );
    }
    if let Some(budget) = policy.turn_budget {
        validate_agent_turn_budget(budget)?;
    }
    Ok(())
}

/// Bound the representation of a stored credential. The value itself is never
/// transformed: it is rejected or kept exactly as written.
pub fn validate_agent_provider_credential(field: &str, value: &str) -> Result<(), String> {
    if value.is_empty()
        || value.len() > MAX_AGENT_PROVIDER_CREDENTIAL_BYTES
        || value.contains('\0')
        || value.contains('\r')
        || value.contains('\n')
    {
        return Err(format!(
            "agentProviders.providers[].{field} must contain 1 to {MAX_AGENT_PROVIDER_CREDENTIAL_BYTES} bytes without NUL or line breaks"
        ));
    }
    Ok(())
}

fn validate_stable_id(label: &str, value: &str) -> Result<(), String> {
    if value.is_empty()
        || value.len() > 64
        || !value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    {
        return Err(format!(
            "{label} must contain 1 to 64 ASCII letters, digits, '-' or '_'"
        ));
    }
    Ok(())
}

fn validate_agent_turn_budget(policy: AgentTurnBudgetSettings) -> Result<(), String> {
    for (name, value) in [
        (
            "maximumCumulativeModelInputTokens",
            policy.maximum_cumulative_model_input_tokens,
        ),
        (
            "maximumCumulativeModelOutputTokens",
            policy.maximum_cumulative_model_output_tokens,
        ),
        ("maximumToolInvocations", policy.maximum_tool_invocations),
        ("maximumToolOutputBytes", policy.maximum_tool_output_bytes),
        (
            "maximumHookFragmentBytes",
            policy.maximum_hook_fragment_bytes,
        ),
        (
            "maximumConsecutiveStalledSteps",
            policy.maximum_consecutive_stalled_steps.map(u64::from),
        ),
    ] {
        if value == Some(0) {
            return Err(format!(
                "agentProviders.modelPolicy.turnBudget.{name} must be positive when set"
            ));
        }
    }
    let values = [
        (
            "maximumPendingInputItems",
            policy.maximum_pending_input_items as u64,
            MAX_AGENT_PENDING_INPUT_ITEMS as u64,
        ),
        (
            "modelStreamIdleTimeoutSeconds",
            policy.model_stream_idle_timeout_seconds,
            MAX_AGENT_IDLE_TIMEOUT_SECONDS,
        ),
        (
            "toolIdleTimeoutSeconds",
            policy.tool_idle_timeout_seconds,
            MAX_AGENT_IDLE_TIMEOUT_SECONDS,
        ),
        (
            "approvalTimeoutSeconds",
            policy.approval_timeout_seconds,
            MAX_AGENT_IDLE_TIMEOUT_SECONDS,
        ),
    ];
    for (name, value, ceiling) in values {
        if value == 0 || value > ceiling {
            return Err(format!(
                "agentProviders.modelPolicy.turnBudget.{name} must be between 1 and {ceiling}"
            ));
        }
    }
    for (name, value) in [
        (
            "maximumInFlightTools",
            policy.maximum_in_flight_tools as u64,
        ),
        (
            "maximumToolCallsPerStep",
            policy.maximum_tool_calls_per_step as u64,
        ),
    ] {
        if value == 0 {
            return Err(format!(
                "agentProviders.modelPolicy.turnBudget.{name} must be positive"
            ));
        }
    }
    Ok(())
}

/// Validate the endpoint stored in the Provider registry. Credentials are
/// validated separately by `validate_agent_provider_credential`, which bounds
/// their representation without altering the stored value.
pub fn validate_agent_provider_base_url(base_url: &str) -> Result<(), String> {
    match UrlPolicy::ENDPOINT.parse(base_url) {
        Ok(_) => Ok(()),
        Err(UrlRejection::Invalid(_)) => {
            Err("agentProviders baseUrl must be a valid URL".to_string())
        }
        Err(_) => Err(
            "agentProviders baseUrl must be an HTTP(S) URL without credentials, query, or fragment"
                .to_string(),
        ),
    }
}
