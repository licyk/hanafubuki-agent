// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

use crate::{
    AgentApplicationService, AgentConfigProblem, AgentConfigRecovery, AgentPluginState, GuestState,
};
use hanafubuki_agent_foundation::{
    diagnostic::{Warning, WarningSource},
    panic::recorded_panics,
};
impl AgentApplicationService {
    /// Every warning the Agent holds now.
    pub async fn warnings(&self) -> Vec<Warning> {
        let mut warnings = self.config_warnings();
        warnings.extend(self.roles().issues().iter().map(|issue| {
            let text = match &issue.role {
                Some(role) => format!("Role `{role}`: {}", issue.message),
                None => format!("Roles: {}", issue.message),
            };
            Warning::new(WarningSource::Roles, text)
        }));
        for plugin in self.plugin_status() {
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
        match self.packages().await {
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
        match self.mcp_snapshot().await {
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
        match self.hooks_list().await {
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
    pub fn config_warnings(&self) -> Vec<Warning> {
        let mut warnings: Vec<Warning> = self
            .config_recoveries()
            .iter()
            .flat_map(recovery_warnings)
            .collect();
        match self.config_layer_warnings() {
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
