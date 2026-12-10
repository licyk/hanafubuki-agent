use crate::{SkillAvailabilityState, SkillToolDependency};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub use hanafubuki_agent_client_types::McpApplicationSnapshot;

/// Whether a referenced credential is configured.
///
/// Diagnostics are read by the Agent model and surfaced in status output, so
/// they report only that a value exists. The value itself belongs to the
/// settings surface the user edits, never to a tool result.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpCredentialPresence {
    pub key: hanafubuki_agent_mcp::McpCredentialKey,
    pub present: bool,
    pub generation: u64,
}

pub use hanafubuki_agent_client_types::McpToolSnapshot;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpLocalStatusSnapshot {
    pub verbose: bool,
    pub settings_revision: u64,
    pub server_count: usize,
    pub connected_count: usize,
    pub connecting_count: usize,
    pub error_count: usize,
    pub disabled_count: usize,
    pub runtime_nonhidden_tool_count: usize,
    pub hidden_tool_count: usize,
    pub credential_key_count: usize,
    pub credential_present_count: usize,
    pub diagnostics_volatile_until_restart: bool,
    pub servers: Vec<McpLocalServerStatus>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpLocalServerStatus {
    pub server_id: hanafubuki_agent_mcp::McpServerId,
    pub transport: String,
    pub configured_target: String,
    pub phase: hanafubuki_agent_mcp::McpConnectionPhase,
    pub enabled: bool,
    pub required: bool,
    pub settings_generation: String,
    pub connection_generation: Option<String>,
    pub catalog_generation: Option<String>,
    pub runtime_tool_count: usize,
    pub hidden_tool_count: usize,
    pub credential_presence: Vec<McpCredentialPresence>,
    pub oauth: hanafubuki_agent_mcp::McpOAuthStatus,
    pub cleanup_pending: bool,
    pub last_error: Option<String>,
    pub reconnect: Option<hanafubuki_agent_mcp::McpReconnectStatus>,
    pub diagnostic_summary: hanafubuki_agent_mcp::McpDiagnosticSummary,
    pub resolved_program: Option<hanafubuki_agent_mcp::McpResolvedProgram>,
    pub capabilities: Option<hanafubuki_agent_mcp::McpCapabilitySnapshot>,
    pub policy: Option<McpLocalPolicySummary>,
    pub tools: Vec<McpToolSnapshot>,
    pub diagnostics: Option<hanafubuki_agent_mcp::McpDiagnosticSnapshot>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpLocalPolicySummary {
    pub connect_timeout_seconds: u64,
    pub initialize_timeout_seconds: u64,
    pub list_timeout_seconds: u64,
    pub call_timeout_seconds: u64,
    pub shutdown_timeout_seconds: u64,
    pub maximum_concurrent_calls: usize,
    pub tool_maximum_concurrent_calls: BTreeMap<String, usize>,
    pub approval_policy: hanafubuki_agent_mcp::McpApprovalPolicy,
    pub tool_approval_policies: BTreeMap<String, hanafubuki_agent_mcp::McpApprovalPolicy>,
    pub exposure_policy: hanafubuki_agent_mcp::McpExposurePolicy,
    pub tool_exposure_policies: BTreeMap<String, hanafubuki_agent_mcp::McpExposurePolicy>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillMcpDependencyStatus {
    pub dependency: SkillToolDependency,
    pub state: SkillAvailabilityState,
    pub reason: Option<String>,
    pub server_generation: Option<String>,
    pub connection_generation: Option<String>,
    pub action: String,
}

/// The complete desired set of credential values.
///
/// The settings surface edits every credential together, so it writes them
/// together: one revision-gated update instead of a chain of per-key writes
/// that can stop halfway and leave the configuration inconsistent. Keys absent
/// from the request are removed.
#[derive(Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct McpCredentialsWriteRequest {
    pub expected_revision: u64,
    pub credentials: BTreeMap<hanafubuki_agent_mcp::McpCredentialKey, String>,
}

impl std::fmt::Debug for McpCredentialsWriteRequest {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("McpCredentialsWriteRequest")
            .field("expected_revision", &self.expected_revision)
            .field("keys", &self.credentials.keys().collect::<Vec<_>>())
            .finish()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct McpServerWriteRequest {
    pub expected_revision: u64,
    pub server: hanafubuki_agent_mcp::McpServerConfig,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct McpServerDeleteRequest {
    pub expected_revision: u64,
    pub server_id: hanafubuki_agent_mcp::McpServerId,
}

pub use hanafubuki_agent_client_types::{
    McpOAuthCallbackRequest, McpOAuthCancelRequest, McpOAuthLoginRequest,
};
