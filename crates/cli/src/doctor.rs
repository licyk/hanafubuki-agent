//! `doctor`: whether the standalone Agent can run here. Each check prints
//! one line (`ok`, `FAIL`, or `skip`); any failure fails the command.

use std::path::Path;

use hanafubuki_agent::sandbox;
use hanafubuki_agent::{
    probe_keyring, AgentConfig, AgentConfigProblem, AgentProviderModelCatalogRequest,
    AgentRoleCatalog, AgentRuntimeHost, AgentSandboxMode, ConfigLayerSource, DataDirLock,
    McpConnectionPhase, ModelMetadata, ModelMetadataSource, ModelReasoningSupport,
};
use hanafubuki_agent_app_server_protocol::maintenance::{
    CheckStatus, DiagnosticCheck, MaintenanceReport,
};

use crate::admin::{block_on, Admin};
use crate::agent::Standalone;
use crate::cli::GlobalArgs;
use crate::exit::{Failure, FAILURE, SUCCESS};
use crate::mcp::phase;

pub(crate) fn run(global: &GlobalArgs, online: bool) -> Result<u8, Failure> {
    let mut report = Report::default();
    let standalone = match Standalone::open(global, AgentRuntimeHost::default()) {
        Ok(standalone) => standalone,
        Err(failure) => {
            report.fail("config", &failure.message);
            return Ok(report.print());
        }
    };
    let config = standalone.runtime.config();
    let default_provider = inspect(
        &mut report,
        config,
        &standalone.runtime.storage_paths().plugins_root,
        &standalone.cwd,
        global.safe_mode,
    );
    let data_dir = &standalone.runtime.storage_paths().root;
    let available = match DataDirLock::acquire(data_dir) {
        Ok(_lock) => {
            report.ok(
                "data",
                &format!("{} (shared access available)", data_dir.display()),
            );
            true
        }
        Err(error) => {
            report.fail("data", &error);
            false
        }
    };
    if !online {
        report.skip(
            "online",
            "the Provider and the MCP servers are reached with --online",
        );
    } else if !available {
        report.skip("online", "the data directory is unavailable");
    } else {
        reach(&mut report, global, &standalone, default_provider);
    }
    standalone.shutdown();
    Ok(report.print())
}

pub(crate) fn serving(
    config: &AgentConfig,
    paths: &hanafubuki_agent::AgentStoragePaths,
    workspace: &Path,
    safe_mode: bool,
) -> MaintenanceReport {
    let mut report = Report::default();
    inspect(
        &mut report,
        config,
        &paths.plugins_root,
        workspace,
        safe_mode,
    );
    report.ok(
        "data",
        &format!("{} (held by the running Agent)", paths.root.display()),
    );
    report.skip("online", "use doctor --online for network checks");
    MaintenanceReport {
        code: report.code(),
        output: report.output(),
        checks: report.checks,
        ..Default::default()
    }
}

fn inspect(
    report: &mut Report,
    config: &AgentConfig,
    plugins_root: &Path,
    workspace: &Path,
    safe_mode: bool,
) -> Option<String> {
    configuration(report, config);
    sandbox(report, config);
    let default_provider = providers(report, config);
    mcp(report, config);
    roles(
        report,
        &AgentRoleCatalog::load_in(config, plugins_root, safe_mode, workspace),
    );
    recoveries(report, config);
    match probe_keyring() {
        Ok(()) => report.ok("keyring", hanafubuki_agent::KEYRING_SERVICE),
        Err(error) => report.fail("keyring", &error),
    }
    default_provider
}

/// The configured sandbox mode, and whether this machine can give it: a
/// mode it cannot is a failure, since every command would fail.
fn sandbox(report: &mut Report, config: &AgentConfig) {
    let Ok(settings) = config.settings() else {
        return;
    };
    let mode = settings
        .sandbox_mode
        .unwrap_or_else(sandbox::platform_default_mode);
    let mode_name = mode.as_str();
    let sandbox = sandbox::Sandbox::detect().with_windows_sandbox(settings.windows.sandbox);
    match (mode, sandbox.status()) {
        (AgentSandboxMode::FullAccess, _) => {
            report.ok("sandbox", "full-access: commands run without a sandbox")
        }
        (_, sandbox::SandboxStatus::Available { backend }) => {
            report.ok("sandbox", &format!("{mode_name}: {backend}"))
        }
        (_, sandbox::SandboxStatus::Unavailable { reason }) => report.fail(
            "sandbox",
            &format!("{mode_name} is unavailable ({reason}); commands fail until sandboxMode is \"full-access\""),
        ),
    }
}

fn configuration(report: &mut Report, config: &AgentConfig) {
    match config.layer_sources() {
        Ok(sources) => {
            for source in sources {
                match source {
                    ConfigLayerSource::User { path, present } => report.ok(
                        "config",
                        &format!(
                            "{}{}",
                            path.display(),
                            if present { "" } else { " (none; the defaults)" }
                        ),
                    ),
                    ConfigLayerSource::Profile { name } => {
                        report.ok("config", &format!("profile `{name}`"))
                    }
                    ConfigLayerSource::Project { path, trusted } => report.ok(
                        "config",
                        &format!(
                            "{}{}",
                            path.display(),
                            if trusted {
                                ""
                            } else {
                                " (not read: the project is not trusted)"
                            }
                        ),
                    ),
                    ConfigLayerSource::Overrides => report.ok("config", "-c overrides"),
                }
            }
        }
        Err(error) => report.fail("config", &error),
    }
}

/// The default Provider's id, when it can run a turn.
fn providers(report: &mut Report, config: &AgentConfig) -> Option<String> {
    let registry = match config.providers() {
        Ok(registry) => registry,
        Err(error) => {
            report.fail("providers", &error);
            return None;
        }
    };
    let default = registry
        .default_provider_id
        .as_deref()
        .and_then(|id| registry.providers.iter().find(|provider| provider.id == id));
    match default {
        None => {
            report.fail(
                "providers",
                &format!(
                    "{} configured, none the default (hanafubuki-agent providers default ID)",
                    registry.providers.len()
                ),
            );
            None
        }
        Some(_) if registry.model_policy.model.is_empty() => {
            report.fail(
                "providers",
                "no model is set (hanafubuki-agent providers default ID --model MODEL)",
            );
            None
        }
        Some(provider) => {
            report.ok(
                "providers",
                &format!(
                    "{} configured; the default {} ({}) runs {}",
                    registry.providers.len(),
                    provider.id,
                    provider.base_url,
                    registry.model_policy.model
                ),
            );
            Some(provider.id.clone())
        }
    }
}

fn mcp(report: &mut Report, config: &AgentConfig) {
    match config.mcp().load() {
        Ok(settings) => {
            let enabled = settings
                .servers
                .iter()
                .filter(|server| server.enabled)
                .count();
            report.ok(
                "mcp",
                &format!("{} configured, {enabled} enabled", settings.servers.len()),
            );
        }
        Err(error) => report.fail("mcp", &error.to_string()),
    }
}

/// The roles, the installed plugins' among them, and what reading them
/// left out. A role that cannot be used is reported, but does not fail: the
/// Agent runs without it.
fn roles(report: &mut Report, catalog: &AgentRoleCatalog) {
    let usable: Vec<&str> = catalog.roles().map(|role| role.name.as_str()).collect();
    let unusable = catalog.unusable().count();
    let unusable = match unusable {
        0 => String::new(),
        count => format!("; {count} unusable"),
    };
    report.ok(
        "roles",
        &format!("{} usable ({}){unusable}", usable.len(), usable.join(", ")),
    );
    for issue in catalog.issues() {
        report.ok("roles", &issue.to_string());
    }
}

/// What the reads above had to fix: a file left read-only fails, since the
/// Agent cannot save a change to it.
fn recoveries(report: &mut Report, config: &AgentConfig) {
    for recovery in config.recoveries() {
        let problem = match &recovery.problem {
            AgentConfigProblem::Unusable { reason } => format!("unusable ({reason})"),
            AgentConfigProblem::Repaired { repairs } => format!("repaired {}", repairs.join("; ")),
        };
        let file = recovery.file.display();
        match &recovery.read_only {
            None => report.ok(
                "config",
                &format!("{file}: {problem}; the original is in .recovery"),
            ),
            Some(error) => report.fail(
                "config",
                &format!("{file}: {problem}; read-only until the Agent restarts: {error}"),
            ),
        }
    }
}

/// Starts the Agent, lists the default Provider's models with what is known
/// of each, and connects the enabled MCP servers.
fn reach(
    report: &mut Report,
    global: &GlobalArgs,
    standalone: &Standalone,
    default_provider: Option<String>,
) {
    let agent = match crate::admin::running(global).and_then(|active| match active {
        Some(agent) => Ok(agent),
        None => standalone.start().map(Admin::Embedded),
    }) {
        Ok(agent) => agent,
        Err(failure) => {
            report.fail("online", &failure.message);
            return;
        }
    };
    if let Some(provider) = default_provider {
        let listed = block_on(&agent, move |agent| async move {
            agent
                .list_provider_models(AgentProviderModelCatalogRequest {
                    provider_ids: Some(vec![provider]),
                })
                .await
        });
        match listed.map(|results| results.into_iter().next()) {
            Ok(Some(result)) => match result.error {
                None => {
                    report.ok(
                        "provider",
                        &format!(
                            "{} answers ({} models)",
                            result.provider_id,
                            result.models.len()
                        ),
                    );
                    for model in &result.models {
                        report.ok(
                            "model",
                            &format!("{}: {}", model.entry.id, model_facts(&model.metadata)),
                        );
                    }
                }
                Some(error) => report.fail("provider", &format!("{}: {error}", result.provider_id)),
            },
            Ok(None) => report.fail("provider", "the default Provider was not reached"),
            Err(failure) => report.fail("provider", &failure.message),
        }
    }
    let servers = standalone.runtime.config().mcp().load();
    for server in servers.map(|settings| settings.servers).unwrap_or_default() {
        if !server.enabled {
            continue;
        }
        let id = server.id.clone();
        let connected = block_on(&agent, move |agent| async move {
            agent
                .apply::<()>(hanafubuki_agent_app_server::ManagementAction::ConnectMcp {
                    id: server.id,
                })
                .await?;
            agent.mcp_snapshot().await
        });
        let status = connected.map(|snapshot| {
            snapshot
                .servers
                .into_iter()
                .find(|status| status.server_id == id)
        });
        match status {
            Ok(Some(status)) if status.phase == McpConnectionPhase::Ready => report.ok(
                "mcp",
                &format!("{} connected ({} tools)", id.as_str(), status.tool_count),
            ),
            Ok(Some(status)) => report.fail(
                "mcp",
                &format!(
                    "{}: {}{}",
                    id.as_str(),
                    phase(status.phase),
                    status
                        .last_error
                        .map(|error| format!(": {error}"))
                        .unwrap_or_default()
                ),
            ),
            Ok(None) => report.fail("mcp", &format!("{}: no status", id.as_str())),
            Err(failure) => report.fail("mcp", &format!("{}: {}", id.as_str(), failure.message)),
        }
    }
}

/// What is known of a model, each fact with its source: `window 200000
/// (reported), thinking low/high (reported), vision no (learned)`;
/// `nothing known` when nothing is.
fn model_facts(metadata: &ModelMetadata) -> String {
    let mut facts = Vec::new();
    if let Some(window) = &metadata.context_window {
        facts.push(format!("window {}", sourced(window.value, window.source)));
    }
    if let Some(output) = &metadata.max_output_tokens {
        facts.push(format!(
            "max output {}",
            sourced(output.value, output.source)
        ));
    }
    if let (Some(reasons), Some(reasoning)) = (metadata.supports_reasoning(), &metadata.reasoning) {
        let levels = match &reasoning.value {
            ModelReasoningSupport::Supported { efforts, .. } if !efforts.is_empty() => efforts
                .iter()
                .map(|effort| effort.as_str())
                .collect::<Vec<_>>()
                .join("/"),
            _ => yes_or_no(reasons).to_string(),
        };
        facts.push(format!("thinking {}", sourced(levels, reasoning.source)));
    }
    if let Some(images) = &metadata.image_input {
        facts.push(format!(
            "vision {}",
            sourced(yes_or_no(images.value), images.source)
        ));
    }
    if facts.is_empty() {
        return "nothing known".to_string();
    }
    facts.join(", ")
}

fn yes_or_no(value: bool) -> &'static str {
    if value {
        "yes"
    } else {
        "no"
    }
}

fn sourced(value: impl std::fmt::Display, source: ModelMetadataSource) -> String {
    format!("{value} ({})", source.label())
}

#[derive(Default)]
struct Report {
    checks: Vec<DiagnosticCheck>,
}

impl Report {
    fn record(&mut self, status: CheckStatus, check: &str, detail: &str) {
        self.checks.push(DiagnosticCheck {
            name: check.to_owned(),
            status,
            detail: detail.to_owned(),
        });
    }

    fn ok(&mut self, check: &str, detail: &str) {
        self.record(CheckStatus::Passed, check, detail);
    }

    fn fail(&mut self, check: &str, detail: &str) {
        self.record(CheckStatus::Failed, check, detail);
    }

    fn skip(&mut self, check: &str, detail: &str) {
        self.record(CheckStatus::Skipped, check, detail);
    }

    fn output(&self) -> String {
        self.checks
            .iter()
            .map(|check| {
                let label = match check.status {
                    CheckStatus::Passed => "ok",
                    CheckStatus::Failed => "FAIL",
                    CheckStatus::Skipped => "skip",
                    CheckStatus::Unknown => "?",
                };
                format!("{label:<6}{:<10}{}", check.name, check.detail)
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn print(&self) -> u8 {
        println!("{}", self.output());
        self.code()
    }

    fn code(&self) -> u8 {
        if self
            .checks
            .iter()
            .any(|check| check.status == CheckStatus::Failed)
        {
            FAILURE
        } else {
            SUCCESS
        }
    }
}
