use hanafubuki_agent_hooks::HookEventName;
use hanafubuki_agent_hooks::HookSource;
use hanafubuki_agent_hooks::HookTrust;
use serde::Deserialize;
use serde::Serialize;
use std::path::PathBuf;

/// One configured hook. Only an enabled hook whose trust is `trusted`
/// runs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentHook {
    /// What `set_hook_enabled` and `trust_hooks` name it by.
    pub key: String,
    pub event: HookEventName,
    pub matcher: Option<String>,
    pub handler: AgentHookHandler,
    pub source: HookSource,
    /// The `hooks.json` or `config.toml` it is configured in.
    pub source_path: PathBuf,
    pub trust: HookTrust,
    pub enabled: bool,
    /// `sha256:<hex>` of its definition, which trusting it records.
    pub current_hash: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum AgentHookHandler {
    Command {
        command: String,
        timeout_sec: u64,
        status_message: Option<String>,
    },
}

/// The hooks configured now, and what in their configuration could not be
/// used.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentHooks {
    pub hooks: Vec<AgentHook>,
    pub diagnostics: Vec<String>,
}
