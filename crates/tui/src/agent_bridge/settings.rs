// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! `/warnings` and the memory store's page onto the facade's calls: the
//! warnings the Agent keeps (the configuration's recoveries and layers, the
//! roles, the plugins, MCP, the hooks, the panics), and the memory's
//! status, the session's contribution and the reset. Memory's settings are
//! the settings center's. What a call found comes back as a
//! [`SettingsReply`]; a failure names the command.

use std::time::{SystemTime, UNIX_EPOCH};

use hanafubuki_agent::panic::recorded_panics;
use hanafubuki_agent::{
    AgentConfigProblem, AgentConfigRecovery, AgentHandle, AgentMemoryContributionMode,
    AgentMemoryStatus, AgentPluginState, AgentSessionId, GuestState,
};

use super::{AgentBridge, AgentReply, TurnUpdate};

/// Where a warning comes from, as `/warnings` counts them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum WarningSource {
    Configuration,
    Roles,
    Plugins,
    InstalledPlugins,
    Mcp,
    Hooks,
    Panics,
    Compaction,
    Interface,
}

impl WarningSource {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Configuration => "configuration",
            Self::Roles => "roles",
            Self::Plugins => "plugins",
            Self::InstalledPlugins => "installed plugins",
            Self::Mcp => "MCP",
            Self::Hooks => "hooks",
            Self::Panics => "panics",
            Self::Compaction => "compaction",
            Self::Interface => "interface",
        }
    }
}

/// One warning: where from, what it says, and when (the time it was
/// found, for a condition that holds now).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Warning {
    pub(crate) source: WarningSource,
    pub(crate) text: String,
    pub(crate) at_unix_ms: u64,
}

impl Warning {
    pub(crate) fn new(source: WarningSource, text: String) -> Self {
        Self {
            source,
            text,
            at_unix_ms: now_unix_ms(),
        }
    }

    /// What dismissing it is remembered by.
    pub(crate) fn key(&self) -> String {
        format!("{}\n{}", self.source.name(), self.text)
    }
}

/// Memory as its page shows it.
#[derive(Clone, Debug)]
pub(crate) struct MemoriesState {
    /// `memory.enabled`.
    pub(crate) enabled: bool,
    /// The store's status, or why it could not be read.
    pub(crate) status: Result<AgentMemoryStatus, String>,
    /// The session's contribution and its revision; `None` with no session.
    pub(crate) contribution: Option<(AgentMemoryContributionMode, u64)>,
    /// What the last change did, for the panel's note.
    pub(crate) note: Option<String>,
}

/// What `/warnings` and the memory store's page ask of the Agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SettingsCall {
    Warnings,
    Memories,
    /// Turns the session's contribution on or off, at the revision read.
    SetContribution {
        enabled: bool,
        revision: u64,
    },
    /// Empties the memory store at the generation read.
    ResetMemory {
        generation: u64,
    },
}

impl SettingsCall {
    fn command(&self) -> &'static str {
        match self {
            Self::Warnings => "warnings",
            _ => "memories",
        }
    }
}

#[derive(Debug)]
pub(crate) enum SettingsReply {
    /// The Agent's warnings, for the interface to add its own to.
    Warnings(Vec<Warning>),
    Memories(Box<MemoriesState>),
    Failed {
        command: &'static str,
        error: String,
    },
}

impl AgentBridge {
    pub(super) fn settings_call(&mut self, call: SettingsCall) {
        let command = call.command();
        let session = self.session_id;
        let backend = self.backend.clone();
        self.spawn(move |agent| async move {
            let reply = run(&agent, &*backend, session, call)
                .await
                .unwrap_or_else(|error| SettingsReply::Failed { command, error });
            Ok(Some(AgentReply::Update(Box::new(TurnUpdate::Settings(
                reply,
            )))))
        });
    }

    /// What the configuration's reads found, at once: for the count the
    /// interface shows at start.
    pub(crate) fn config_warnings(&self) -> Vec<Warning> {
        config_warnings(&self.agent)
    }
}

async fn run(
    agent: &AgentHandle,
    backend: &dyn super::backend::AgentBackend,
    session: Option<AgentSessionId>,
    call: SettingsCall,
) -> Result<SettingsReply, String> {
    let note = match call {
        SettingsCall::Warnings => return Ok(SettingsReply::Warnings(agent_warnings(agent).await)),
        SettingsCall::Memories => None,
        SettingsCall::SetContribution { enabled, revision } => {
            let session = session.ok_or("there is no session yet")?;
            backend
                .set_memory_contribution(session, revision, enabled)
                .await?;
            None
        }
        SettingsCall::ResetMemory { generation } => {
            backend.reset_memory(generation).await?;
            Some("Memory was reset: the memories and their sources are gone.".to_string())
        }
    };
    // The store is the driven Agent's: a peer's memories are its own.
    let enabled = backend.settings_view().await?.settings.memory.enabled;
    let contribution = match session {
        Some(session) => Some(contribution_of(
            backend.memory_contribution(session).await?,
        )?),
        None => None,
    };
    Ok(SettingsReply::Memories(Box::new(MemoriesState {
        enabled,
        status: backend.memory_status().await,
        contribution,
        note,
    })))
}

/// The panel's pair from what the backend reports.
fn contribution_of(
    result: hanafubuki_agent_app_server_protocol::payload::MemoryContributionResult,
) -> Result<(AgentMemoryContributionMode, u64), String> {
    let mode = serde_json::from_value(serde_json::Value::String(result.mode))
        .map_err(|error| format!("the contribution was not read: {error}"))?;
    Ok((mode, result.revision))
}

/// Every warning the Agent holds now.
async fn agent_warnings(agent: &AgentHandle) -> Vec<Warning> {
    let mut warnings = config_warnings(agent);
    warnings.extend(agent.roles().issues().iter().map(|issue| {
        let text = match &issue.role {
            Some(role) => format!("Role `{role}`: {}", issue.message),
            None => format!("Roles: {}", issue.message),
        };
        Warning::new(WarningSource::Roles, text)
    }));
    for plugin in agent.plugin_status() {
        let failed = (plugin.state == AgentPluginState::Failed).then(|| {
            plugin
                .error
                .clone()
                .unwrap_or_else(|| "it failed".to_string())
        });
        for problem in failed.into_iter().chain(plugin.warning.clone()) {
            let text = format!("Plugin `{}`: {problem}", plugin.name);
            warnings.push(Warning::new(WarningSource::Plugins, text));
        }
    }
    match agent.packages().await {
        Ok(packages) => {
            for package in packages {
                let guest = package.guest.as_ref().map(|guest| &guest.status);
                let failed = guest
                    .filter(|status| status.state == GuestState::Failed)
                    .map(|status| {
                        let error = status.error.as_deref().unwrap_or("it stopped");
                        format!("its code failed: {error}")
                    });
                let guest_issues = guest.into_iter().flat_map(|status| &status.issues);
                for issue in package
                    .issues
                    .iter()
                    .chain(failed.as_ref())
                    .chain(guest_issues)
                {
                    let text = format!("Installed plugin `{}`: {issue}", package.id);
                    warnings.push(Warning::new(WarningSource::InstalledPlugins, text));
                }
            }
        }
        Err(error) => warnings.push(Warning::new(
            WarningSource::InstalledPlugins,
            format!("The installed plugins could not be read: {error}"),
        )),
    }
    match agent.mcp_snapshot().await {
        Ok(snapshot) => {
            for repair in snapshot.settings_repairs {
                let text = format!("mcp.toml: {}", repair.detail);
                warnings.push(Warning::new(WarningSource::Mcp, text));
            }
            for summary in snapshot.diagnostics {
                if let Some(entry) = summary.headline {
                    let text = format!(
                        "MCP server `{}`: {} {}",
                        summary.server_id.as_str(),
                        entry.message,
                        entry.next_step
                    );
                    warnings.push(Warning {
                        source: WarningSource::Mcp,
                        text: text.trim_end().to_string(),
                        at_unix_ms: entry.timestamp_unix_ms,
                    });
                }
            }
        }
        Err(error) => warnings.push(Warning::new(
            WarningSource::Mcp,
            format!("The MCP servers' state could not be read: {error}"),
        )),
    }
    match agent.hooks_list().await {
        Ok(hooks) => warnings.extend(
            hooks
                .diagnostics
                .into_iter()
                .map(|diagnostic| Warning::new(WarningSource::Hooks, diagnostic)),
        ),
        Err(error) => warnings.push(Warning::new(
            WarningSource::Hooks,
            format!("The hooks could not be read: {error}"),
        )),
    }
    warnings.extend(recorded_panics().recent.into_iter().map(|fault| Warning {
        source: WarningSource::Panics,
        text: format!(
            "A panic in `{}` at {}: {}",
            fault.thread, fault.location, fault.message
        ),
        at_unix_ms: fault.at_unix_millis,
    }));
    warnings
}

/// The configuration's recoveries and what its layers could not use.
fn config_warnings(agent: &AgentHandle) -> Vec<Warning> {
    let mut warnings: Vec<Warning> = agent
        .config_recoveries()
        .iter()
        .flat_map(recovery_warnings)
        .collect();
    match agent.config_layer_warnings() {
        Ok(layers) => warnings.extend(
            layers
                .into_iter()
                .map(|text| Warning::new(WarningSource::Configuration, text)),
        ),
        Err(error) => warnings.push(Warning::new(
            WarningSource::Configuration,
            format!("The configuration could not be read: {error}"),
        )),
    }
    warnings
}

fn recovery_warnings(recovery: &AgentConfigRecovery) -> Vec<Warning> {
    let file = recovery.file.display();
    let read_only = recovery
        .read_only
        .as_ref()
        .map(|reason| format!(" It is read-only until the Agent restarts: {reason}."))
        .unwrap_or_default();
    let texts = match &recovery.problem {
        AgentConfigProblem::Unusable { reason } => vec![format!(
            "{file} could not be read ({reason}); the defaults are used, and the file is kept \
             in .recovery.{read_only}"
        )],
        AgentConfigProblem::Repaired { repairs } => repairs
            .iter()
            .map(|repair| format!("{file} was repaired: {repair}.{read_only}"))
            .collect(),
    };
    texts
        .into_iter()
        .map(|text| Warning {
            source: WarningSource::Configuration,
            text,
            at_unix_ms: recovery.recorded_at_unix_ms,
        })
        .collect()
}

fn now_unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis() as u64)
}
