use hanafubuki_agent_foundation::agent_settings::ModelReasoningEffort;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// What one model is configured as. Each fact set beats what the Agent
/// learned from the Provider's refusals, what its model list reports and
/// the built-in table; for this model, the window also beats the policy's
/// `contextWindowTokens`. An unset fact leaves the others to say.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentModelOverrideSettings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_window_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_output_tokens: Option<u64>,
    /// The bytes of UTF-8 one token is estimated at when this model's
    /// requests are counted rather than reported. Unset: what its listing,
    /// a measurement or the default says. In thousandths of a byte:
    /// `"bytesPerToken": 3200` is 3.2 bytes to a token.
    #[serde(
        default,
        rename = "bytesPerToken",
        skip_serializing_if = "Option::is_none"
    )]
    pub bytes_per_token_millis: Option<u64>,
    #[serde(default, skip_serializing_if = "AgentModelImageInput::is_auto")]
    pub image_input: AgentModelImageInput,
    /// The levels the model takes, in place of the known ones; empty: it
    /// takes no reasoning parameter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_efforts: Option<Vec<ModelReasoningEffort>>,
    /// The tool kinds the endpoint's decoder takes. Unset: the protocol's,
    /// then what a refusal taught; `"functions"`: function tools alone
    /// (`apply_patch` as a JSON function, no native namespace, tool search
    /// or hosted web search).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_encoding: Option<AgentModelToolEncoding>,
}

/// How an endpoint's decoder takes tools.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentModelToolEncoding {
    /// Whatever the protocol sends.
    Native,
    /// Function tools alone.
    Functions,
}

/// Whether the model reads images.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentModelImageInput {
    /// What is known of the model: its listing, a refusal.
    #[default]
    Auto,
    /// Images are sent whatever is known; a refusal still falls back for
    /// its request. The policy's `imageInput = "disabled"` still wins.
    Supported,
    /// Images are never sent.
    Unsupported,
}

impl AgentModelImageInput {
    fn is_auto(&self) -> bool {
        *self == Self::Auto
    }

    /// The configured fact: none for `Auto`.
    pub fn configured(self) -> Option<bool> {
        match self {
            Self::Auto => None,
            Self::Supported => Some(true),
            Self::Unsupported => Some(false),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentProviderRegistrySettings {
    pub revision: u64,
    pub default_provider_id: Option<String>,
    pub model_policy: AgentModelPolicySettings,
    pub providers: Vec<AgentProviderSettings>,
}

/// How the Agent runs a model, independent of where the model comes from.
///
/// One policy applies to every Provider, the model included. A Provider
/// contributes its endpoint and credentials; it does not carry its own model,
/// reasoning, context, or compaction settings. Values that only one protocol understands are stored
/// here regardless and narrowed at resolution time, so switching the active
/// Provider never silently discards what the user configured.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentModelPolicySettings {
    /// The model to run. Empty until one is chosen; a conversation may be
    /// created in that state, but it cannot admit a turn.
    pub model: String,
    pub reasoning_effort: Option<ModelReasoningEffort>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan_reasoning_effort: Option<ModelReasoningEffort>,
    pub input_capabilities: AgentInputCapabilitiesSettings,
    pub context_window_tokens: Option<u64>,
    pub auto_compaction_enabled: bool,
    pub auto_compact_threshold_percent: u8,
    pub remote_compaction: AgentRemoteCompactionCapability,
    pub turn_budget: Option<AgentTurnBudgetSettings>,
}

impl Default for AgentModelPolicySettings {
    fn default() -> Self {
        Self {
            model: String::new(),
            reasoning_effort: None,
            plan_reasoning_effort: None,
            input_capabilities: AgentInputCapabilitiesSettings::default(),
            context_window_tokens: None,
            auto_compaction_enabled: true,
            auto_compact_threshold_percent: DEFAULT_AGENT_AUTO_COMPACT_THRESHOLD_PERCENT,
            remote_compaction: AgentRemoteCompactionCapability::Disabled,
            turn_budget: None,
        }
    }
}

/// A host-owned provider is identified independently of its editable label,
/// endpoint, and the identifiers allocated to user-created providers.
#[derive(
    Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "camelCase")]
pub struct AgentProviderSource {
    pub owner: String,
    pub id: String,
}

/// Where a model comes from: one endpoint and its credentials. Which model runs
/// there, and how, belongs to `AgentModelPolicySettings`.
///
/// The API token and custom request-header values are stored verbatim: this
/// application deliberately keeps the original string the user typed, so the
/// value can be read back, displayed, and edited in place. There is no
/// platform keyring indirection, no generation counter, and no presence-only
/// projection for a manually created Provider. Managed credentials stay in
/// the settings file and are omitted from public registry snapshots.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentProviderSettings {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub managed_by: Option<AgentProviderSource>,
    pub display_name: String,
    pub enabled: bool,
    pub protocol: AgentModelProtocol,
    pub base_url: String,
    pub api_token: Option<String>,
    #[serde(default)]
    pub request_headers: Vec<AgentProviderHeaderSettings>,
    /// What the person configured per model, by model id.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub models: BTreeMap<String, AgentModelOverrideSettings>,
}

/// A custom request header. The name is the identity: header names are unique
/// per Provider, so no synthetic id is carried alongside them.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentProviderHeaderSettings {
    pub name: String,
    pub value: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentInputCapabilitiesSettings {
    pub image_input: AgentImageInputPolicy,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentImageInputPolicy {
    #[default]
    Auto,
    Disabled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentModelProtocol {
    Responses,
    ChatCompletions,
    AnthropicMessages,
    GeminiGenerateContent,
    GeminiInteractions,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentRemoteCompactionCapability {
    #[default]
    Disabled,
    ResponsesCompact,
    ResponsesCompactV2,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentTurnBudgetSettings {
    pub maximum_cumulative_model_input_tokens: Option<u64>,
    pub maximum_cumulative_model_output_tokens: Option<u64>,
    pub maximum_tool_invocations: Option<u64>,
    pub maximum_tool_output_bytes: Option<u64>,
    pub maximum_hook_fragment_bytes: Option<u64>,
    pub maximum_pending_input_items: usize,
    pub maximum_in_flight_tools: usize,
    pub maximum_consecutive_stalled_steps: Option<u32>,
    pub model_stream_idle_timeout_seconds: u64,
    pub tool_idle_timeout_seconds: u64,
    pub approval_timeout_seconds: u64,
}

pub const DEFAULT_AGENT_AUTO_COMPACT_THRESHOLD_PERCENT: u8 = 80;
