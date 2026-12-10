//! `hanafubuki-agent [PROMPT]` and `hanafubuki-agent resume`: the terminal
//! interface, on a terminal.

use std::io::IsTerminal;

use hanafubuki_agent::{AgentConfig, AgentSessionId, ConfigLayers, RemoteConfig};
use hanafubuki_agent_tui::{TuiEvents, TuiOptions, TuiResume};

use crate::cli::GlobalArgs;
use crate::exit::{Failure, SUCCESS};
use crate::update_check::{self, AtLaunch};
use std::sync::Arc;

/// `resume [ID] [PROMPT]`, `resume --last [PROMPT]`: with neither an id nor
/// `--last`, the interface opens on the resume picker.
pub(crate) fn resume(
    global: &GlobalArgs,
    session: Option<String>,
    prompt: Option<String>,
    last: bool,
) -> Result<u8, Failure> {
    let (resume, prompt) = match (last, session, prompt) {
        (true, _, Some(_)) => {
            return Err(Failure::usage("`resume --last` takes no session id"));
        }
        (true, prompt, None) => (TuiResume::Last, prompt),
        (false, Some(id), prompt) => {
            let id = id
                .parse()
                .map(AgentSessionId::new)
                .map_err(|_| Failure::usage(format!("`{id}` is not a session id")))?;
            (TuiResume::Session(id), prompt)
        }
        (false, None, _) => (TuiResume::Picker, None),
    };
    run(global, prompt, Some(resume))
}

pub(crate) fn run(
    global: &GlobalArgs,
    prompt: Option<String>,
    resume: Option<TuiResume>,
) -> Result<u8, Failure> {
    if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
        return Err(Failure::usage(
            "the terminal interface needs a terminal; run one turn with \
             `hanafubuki-agent exec PROMPT`",
        ));
    }
    if global.connect.is_some()
        && (global.safe_mode
            || global.log_level.is_some()
            || global.instructions_file.is_some()
            || !global.overrides.is_empty())
    {
        return Err(Failure::usage("set --safe-mode, --log-level, --instructions-file and -c on the server at startup; --connect uses its running configuration"));
    }
    let events = TuiEvents::new();
    let dirs = crate::agent::dirs(global)?;
    let config = AgentConfig::layered(
        &dirs.config_dir,
        ConfigLayers {
            profile: global.profile.clone(),
            overrides: crate::agent::overrides(global)?,
            ..Default::default()
        },
    );
    let settings = config.settings().map_err(Failure::new)?;
    let mut options = serde_json::Map::new();
    for &key in hanafubuki_agent::REMOTE_CONFIG_KEYS {
        if let Some(value) = settings.plugin_options.value("remote", key) {
            options.insert(key.to_owned(), value.clone());
        }
    }
    let profile: RemoteConfig =
        serde_json::from_value(options.into()).map_err(|e| Failure::new(e.to_string()))?;
    let endpoint = match global.connect.as_deref() {
        Some("configured") if profile.url.is_empty() => {
            return Err(Failure::usage("no remote endpoint is configured"))
        }
        Some("configured") => Some(profile.url.clone()),
        other => other.map(str::to_owned),
    };
    let update_notice = if endpoint.is_none() {
        match update_check::at_launch(
            &config,
            &dirs.data_dir,
            events.update_notifier(),
            prompt.is_some(),
        ) {
            AtLaunch::Interface(notice) => notice,
            AtLaunch::Exit(result) => return result,
        }
    } else {
        None
    };
    let launch_args = global.clone();
    let local: hanafubuki_agent_tui::TuiLocalDaemon =
        Arc::new(move || crate::daemon::local_target(&launch_args));
    let target = match &endpoint {
        Some(url) => profile.for_endpoint(url, true),
        None => local().map_err(Failure::new)?,
    };
    let io =
        hanafubuki_agent_runtime::ContainedRuntime::start("terminal-io").map_err(Failure::new)?;
    let client = events.client(target);
    let service = client.service();
    let connect = service.clone();
    let ready = io
        .block_on(async move { connect.connect().await })
        .map_err(|e| Failure::new(e.to_string()))?;
    ready.map_err(Failure::new)?;
    let backend = client
        .into_backend(&events, io.handle())
        .map_err(Failure::new)?;
    let roots = invocation_roots(global, endpoint.is_some())?;
    let directory = roots
        .first()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    let options = TuiOptions {
        prompt,
        model: global.model.clone(),
        role: global.role.clone(),
        directory,
        resume,
        no_alt_screen: global.no_alt_screen,
        update_notice,
        maintenance: Some(maintenance(global.clone(), events.update_notifier())),
        connection_profile: profile,
        endpoint,
        local_daemon: Some(local),
        workspace_roots: roots,
        permission: global.permission_mode.map(|v| match v {
            crate::cli::PermissionMode::Manual => hanafubuki_agent::AgentPermissionMode::Manual,
            crate::cli::PermissionMode::AutoReview => {
                hanafubuki_agent::AgentPermissionMode::AutoReview
            }
            crate::cli::PermissionMode::FullAccess => {
                hanafubuki_agent::AgentPermissionMode::FullAccess
            }
        }),
    };
    let result = hanafubuki_agent_tui::run(events, &io, backend, options);
    service.stop();
    drop(service);
    io.shutdown(std::time::Duration::from_secs(2))
        .map_err(Failure::new)?;
    if let Some(session) = result.map_err(Failure::new)? {
        let data_dir = global.data_dir.as_ref().map(|_| dirs.data_dir.as_path());
        if let Some(hint) = resume_hint(Some(session.session_id), data_dir) {
            print!("{hint}");
            if let Some(url) = session.endpoint {
                print!(" --connect {}", quoted(&url));
            }
            println!();
        }
    }
    Ok(SUCCESS)
}

fn invocation_roots(global: &GlobalArgs, remote: bool) -> Result<Vec<std::path::PathBuf>, Failure> {
    let mut roots = Vec::new();
    if remote {
        if let Some(cwd) = &global.cd {
            roots.push(cwd.clone())
        }
        if roots.is_empty() && !global.add_dirs.is_empty() {
            roots.push(".".into());
        }
        roots.extend(global.add_dirs.iter().cloned());
    } else {
        let cwd = std::env::current_dir().map_err(|e| Failure::new(e.to_string()))?;
        let primary = cwd.join(global.cd.as_deref().unwrap_or(&cwd));
        roots.push(primary.clone());
        roots.extend(global.add_dirs.iter().map(|path| cwd.join(path)));
    }
    Ok(roots)
}
fn quoted(value: &str) -> String {
    let value = if cfg!(windows) {
        value.replace('\'', "''")
    } else {
        value.replace('\'', "'\\''")
    };
    format!("'{value}'")
}
fn resume_hint(
    session: Option<AgentSessionId>,
    data_dir: Option<&std::path::Path>,
) -> Option<String> {
    let session = session?;
    let mut command = format!("hanafubuki-agent resume {}", session.value());
    if let Some(directory) = data_dir {
        let directory = directory.to_string_lossy();
        // Single quotes are literal in POSIX shells and PowerShell; only the
        // spelling of an embedded quote differs.
        let directory = if cfg!(windows) {
            directory.replace('\'', "''")
        } else {
            directory.replace('\'', "'\\''")
        };
        command.push_str(&format!(" --data-dir '{directory}'"));
    }
    Some(format!("To continue this session, run:\n  {command}"))
}

fn maintenance(
    global: crate::cli::GlobalArgs,
    notifier: hanafubuki_agent_tui::TuiUpdateNotifier,
) -> hanafubuki_agent_tui::TuiMaintenance {
    hanafubuki_agent_tui::TuiMaintenance(std::sync::Arc::new(move |action| {
        use hanafubuki_agent_tui::TuiMaintenanceAction;
        let code = match action {
            TuiMaintenanceAction::CheckUpdates => {
                crate::update::run_notifying(&global, true, false, Some(&notifier))
            }
            TuiMaintenanceAction::Update => crate::update::run(&global, false, false),
            TuiMaintenanceAction::Doctor => crate::doctor::run_in_tui(&global),
        }
        .map_err(|failure| failure.message)?;
        if code == 0 {
            Ok(())
        } else {
            Err(format!(
                "Maintenance finished with exit code {code}; see the report above"
            ))
        }
    }))
}

#[cfg(test)]
mod tests;
