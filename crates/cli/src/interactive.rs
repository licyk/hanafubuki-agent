//! `hanafubuki-agent [PROMPT]` and `hanafubuki-agent resume`: the terminal
//! interface, on a terminal.

use std::io::IsTerminal;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;

use hanafubuki_agent::{AgentConfig, AgentSessionId, ConfigLayers};
use hanafubuki_agent_tui::{TuiEvents, TuiOptions, TuiResume};
use hanafubuki_agent_update::Installation;

use crate::cli::GlobalArgs;
use crate::exit::{Failure, SUCCESS};
use crate::update_check::{self, AtLaunch};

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
        && (global.safe_mode || global.log_level.is_some() || !global.overrides.is_empty())
    {
        return Err(Failure::usage("set --safe-mode, --log-level and -c on the server at startup; --connect uses its running configuration"));
    }
    let mut events = TuiEvents::new();
    let installation = Installation::current().ok();
    let executable = installation
        .as_ref()
        .map(|i| i.executable().system().to_owned());
    let restart_path = executable.clone();
    let restart_args = global.clone();
    events.on_local_daemon_restart_with_mode(move |pid, mode| {
        crate::daemon::local_target(
            &restart_args,
            crate::daemon::Launch::Restart {
                pid,
                force: mode == hanafubuki_agent_tui::DaemonRestart::Force,
            },
            restart_path.as_deref(),
        )
        .map(|_| ())
    });
    let dirs = crate::agent::dirs(global)?;
    let config = AgentConfig::layered(
        &dirs.config_dir,
        ConfigLayers {
            profile: global.profile.clone(),
            overrides: crate::agent::overrides(global)?,
            ..Default::default()
        },
    );
    let profile = crate::remote::connection_profile(&config)?;
    let endpoint = match global.connect.as_deref() {
        Some("configured") if profile.url.is_empty() => {
            return Err(Failure::usage("no remote endpoint is configured"))
        }
        Some("configured") => Some(profile.url.clone()),
        other => other.map(str::to_owned),
    };
    hanafubuki_agent::startup_timings::mark("configuration");
    let update_notice = if let Some(local) = installation.as_ref().filter(|_| endpoint.is_none()) {
        match update_check::at_launch(
            local.clone(),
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
    hanafubuki_agent::startup_timings::mark("update");
    let launch_args = global.clone();
    let launch_path = executable.clone();
    let local: hanafubuki_agent_tui::TuiLocalDaemon = Arc::new(move || {
        crate::daemon::local_target(
            &launch_args,
            crate::daemon::Launch::Terminal,
            launch_path.as_deref(),
        )
        .map(|(config, _)| config)
    });
    let target = match &endpoint {
        Some(url) => profile.for_endpoint(url, true),
        None => {
            let mode = if matches!(resume, Some(TuiResume::Session(_))) {
                crate::daemon::Launch::Resume
            } else {
                crate::daemon::Launch::Terminal
            };
            let (target, peer) = crate::daemon::local_target(global, mode, executable.as_deref())
                .map_err(Failure::new)?;
            if peer.protocol != hanafubuki_agent_app_server_protocol::error::PROTOCOL_VERSION {
                let cli = hanafubuki_agent_update::current_version();
                if !hanafubuki_agent_update::Version::parse(&peer.version)
                    .is_ok_and(|v| v.cmp_precedence(&cli).is_lt())
                {
                    return Err(Failure::new(format!(
                        "Local daemon {} uses protocol {}; CLI {cli} requires protocol {}.",
                        peer.version,
                        peer.protocol,
                        hanafubuki_agent_app_server_protocol::error::PROTOCOL_VERSION
                    )));
                }
                let Some(mode) = hanafubuki_agent_tui::daemon_recovery_choice(
                    &peer.version,
                    peer.protocol,
                    peer.instance.pid,
                )
                .map_err(Failure::new)?
                else {
                    return Ok(SUCCESS);
                };
                crate::daemon::local_target(
                    global,
                    crate::daemon::Launch::Restart {
                        pid: peer.instance.pid,
                        force: mode == hanafubuki_agent_tui::DaemonRestart::Force,
                    },
                    executable.as_deref(),
                )
                .map_err(Failure::new)?;
            }
            target
        }
    };
    let io =
        hanafubuki_agent_runtime::ContainedRuntime::start("terminal-io").map_err(Failure::new)?;
    let client = events.client(target);
    let service = client.service();
    let backend = client.connect(&events, &io).map_err(Failure::new)?;
    let roots = invocation_roots(global, endpoint.is_some())?;
    let directory = roots
        .first()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    let options = TuiOptions {
        prompt,
        safe_mode: global.safe_mode,
        model: global.model.clone(),
        role: global.role.clone(),
        directory,
        resume,
        no_alt_screen: global.no_alt_screen,
        update_notice,
        connection_profile: profile,
        endpoint,
        local_daemon: Some(local),
        local_cli_version: installation.map(|installation| {
            Arc::new(move || {
                installation
                    .installed_version()
                    .ok()
                    .flatten()
                    .map(|v| v.to_string())
            }) as hanafubuki_agent_tui::TuiLocalCliVersion
        }),
        workspace_roots: roots,
        instructions_file: global
            .instructions_file
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned()),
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
    let exit = result.map_err(Failure::new)?;
    if exit.restart_tui {
        let path = executable
            .as_deref()
            .ok_or_else(|| Failure::new("the local CLI path is unavailable"))?;
        return relaunch(path, global, exit.session.map(|s| s.session_id));
    }
    if let Some(session) = exit.session {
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

fn relaunch_command(path: &Path, global: &GlobalArgs, session: Option<AgentSessionId>) -> Command {
    let mut command = Command::new(path);
    let mut launch = global.clone();
    if session.is_some() {
        // Reapplying launch-time overrides could undo changes made in the session.
        launch.instructions_file = None;
        launch.permission_mode = None;
    }
    crate::daemon::launch_args(&mut command, &launch);
    if global.no_alt_screen {
        command.arg("--no-alt-screen");
    }
    if let Some(session) = session {
        command.arg("resume").arg(session.value().to_string());
    } else {
        if let Some(model) = &global.model {
            command.arg("--model").arg(model);
        }
        if let Some(role) = &global.role {
            command.arg("--role").arg(role);
        }
    }
    command
}

fn relaunch(
    path: &Path,
    global: &GlobalArgs,
    session: Option<AgentSessionId>,
) -> Result<u8, Failure> {
    let mut command = relaunch_command(path, global, session);
    let failure = |error| {
        let hint = resume_hint(session, global.data_dir.as_deref()).unwrap_or_default();
        Failure::new(format!("could not reopen the updated TUI: {error}\n{hint}"))
    };
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        Err(failure(command.exec()))
    }
    #[cfg(not(unix))]
    {
        let status = command.status().map_err(failure)?;
        Ok(status
            .code()
            .and_then(|v| u8::try_from(v).ok())
            .unwrap_or(crate::exit::FAILURE))
    }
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

#[cfg(test)]
mod tests;
