use hanafubuki_agent_mcp::McpServerConfig;
use serde::Deserialize;
use serde::Serialize;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpApplicationSnapshot {
    #[serde(default)]
    pub credential_names: Vec<hanafubuki_agent_mcp::McpCredentialKey>,
    pub settings: hanafubuki_agent_mcp::McpSettings,
    pub servers: Vec<hanafubuki_agent_mcp::McpServerStatus>,
    pub oauth: Vec<hanafubuki_agent_mcp::McpOAuthStatus>,
    pub tools: Vec<McpToolSnapshot>,
    pub hidden_tool_count: usize,
    pub pending_elicitations: Vec<hanafubuki_agent_mcp::McpElicitationRequest>,
    /// Each configured server's current diagnostics, in `settings.servers`
    /// order.
    pub diagnostics: Vec<hanafubuki_agent_mcp::McpDiagnosticSummary>,
    /// What reading the settings file repaired since the Agent started; the
    /// repaired file no longer shows it.
    pub settings_repairs: Vec<hanafubuki_agent_mcp::McpSettingsRepair>,
    /// What a server the user adds starts with.
    pub server_defaults: hanafubuki_agent_mcp::McpServerDefaults,
    /// The servers the enabled installed plugins run, which `settings`
    /// does not hold and the user does not edit.
    pub plugin_servers: Vec<McpPluginServerSnapshot>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpToolSnapshot {
    pub server_id: hanafubuki_agent_mcp::McpServerId,
    pub remote_name: String,
    pub model_name: String,
    pub title: Option<String>,
    pub description: String,
    pub model_visible: bool,
    pub app_visible: bool,
    pub hints: hanafubuki_agent_mcp::McpToolHints,
    pub exposure: hanafubuki_agent_mcp::McpExposurePolicy,
    pub approval: hanafubuki_agent_mcp::McpApprovalPolicy,
    pub connection_generation: String,
    pub catalog_generation: String,
    pub tool_generation: String,
    pub input_schema: serde_json::Value,
    pub output_schema: Option<serde_json::Value>,
    pub schema_digest: String,
}

/// A plugin's server as the MCP manager shows it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpPluginServerSnapshot {
    pub plugin: String,
    pub server: McpServerConfig,
    pub status: hanafubuki_agent_mcp::McpServerStatus,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct McpOAuthCallbackRequest {
    pub server_id: hanafubuki_agent_mcp::McpServerId,
    pub flow_id: hanafubuki_agent_mcp::McpOAuthFlowId,
    pub callback_url: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct McpOAuthCancelRequest {
    pub server_id: hanafubuki_agent_mcp::McpServerId,
    pub flow_id: hanafubuki_agent_mcp::McpOAuthFlowId,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct McpOAuthLoginRequest {
    pub server_id: hanafubuki_agent_mcp::McpServerId,
    pub redirect_uri: String,
}
