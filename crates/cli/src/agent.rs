//! The standalone Agent a command runs on: its runtime composed from the
//! global flags, the process's panic hook and log file, and, for the
//! commands that need it, the running Agent.

use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use hanafubuki_agent::logging;
use hanafubuki_agent::{
    panic, AgentAvailability, AgentDirs, AgentHandle, AgentRuntime, AgentRuntimeHost,
    AgentRuntimeOptions, AgentStartOptions, AgentStoragePaths, ConfigOverrides,
    AGENT_SHUTDOWN_BUDGET,
};

use crate::cli::GlobalArgs;
use crate::exit::Failure;

/// How long a command waits for the Agent to start: recovery reads every
/// session's index row, and the plugins start in turn.
const START_TIMEOUT: Duration = Duration::from_secs(120);

/// Only sample the index when a startup wait expires. A large history can
/// take several waits to rebuild even while the server is making progress.
pub(crate) struct HistoryProgress(SystemTime);

impl HistoryProgress {
    pub(crate) fn start() -> Self {
        Self(SystemTime::now())
    }

    pub(crate) fn advanced(&mut self, storage: &AgentStoragePaths) -> bool {
        if let Some(updated) = storage
            .history_index_modified()
            .filter(|time| *time > self.0)
        {
            self.0 = updated;
            return true;
        }
        false
    }
}

pub(crate) struct Standalone {
    /// Shared with the terminal interface, which moves its working
    /// directory (`/cd`).
    pub(crate) runtime: Arc<AgentRuntime>,
    pub(crate) dirs: AgentDirs,
    pub(crate) cwd: PathBuf,
}

impl Standalone {
    /// Composes the Agent from the global flags with `host`'s sinks, then
    /// installs the panic hook and the log file; nothing starts yet.
    pub(crate) fn open(global: &GlobalArgs, host: AgentRuntimeHost) -> Result<Self, Failure> {
        Self::open_in(global, dirs(global)?, host)
    }

    /// [`Self::open`] in the directories `dirs`, not the flags' or the
    /// environment's.
    pub(crate) fn open_in(
        global: &GlobalArgs,
        dirs: AgentDirs,
        host: AgentRuntimeHost,
    ) -> Result<Self, Failure> {
        let cwd = match &global.cd {
            Some(directory) => directory.clone(),
            None => std::env::current_dir()
                .map_err(|error| Failure::new(format!("the working directory: {error}")))?,
        };
        let runtime = AgentRuntime::standalone(
            AgentRuntimeOptions {
                dirs: dirs.clone(),
                bundled_skills: None,
                cwd: cwd.clone(),
                add_dirs: global.add_dirs.clone(),
                profile: global.profile.clone(),
                overrides: overrides(global)?,
                start: AgentStartOptions {
                    safe_mode: global.safe_mode,
                    ..AgentStartOptions::default()
                },
            },
            host,
        )
        .map_err(Failure::new)?;
        panic::configure_crash_record(runtime.storage_paths().crash_record_file.clone());
        panic::install_panic_hook(logging::logging_blocked);
        let level = runtime
            .config()
            .standalone_settings()
            .map_err(Failure::new)?
            .log_level;
        if let Err(error) =
            logging::install_file_logger(&runtime.storage_paths().logs_dir, level.into())
        {
            eprintln!("warning: the log file is not written: {error}");
        }
        Ok(Self {
            runtime: Arc::new(runtime),
            cwd,
            dirs,
        })
    }

    /// Starts the Agent and waits until it runs.
    pub(crate) fn start(&self) -> Result<AgentHandle, Failure> {
        let mut history = HistoryProgress::start();
        self.runtime.start();
        loop {
            match self.runtime.wait_until_started(START_TIMEOUT) {
                Err(error)
                    if matches!(error.availability, AgentAvailability::Starting)
                        && history.advanced(self.runtime.storage_paths()) => {}
                result => return result.map_err(|error| Failure::new(error.to_string())),
            }
        }
    }

    pub(crate) fn shutdown(self) {
        for diagnostic in self.runtime.shutdown(AGENT_SHUTDOWN_BUDGET) {
            eprintln!(
                "warning: {} did not stop: {}",
                diagnostic.worker, diagnostic.message
            );
        }
    }
}

/// Runs `command` on the started Agent, then shuts it down whatever the
/// command's result.
pub(crate) fn with_agent<T>(
    global: &GlobalArgs,
    command: impl FnOnce(&AgentHandle) -> Result<T, Failure>,
) -> Result<T, Failure> {
    with_agent_in(global, dirs(global)?, command)
}

/// [`with_agent`] on an Agent in the directories `dirs`.
pub(crate) fn with_agent_in<T>(
    global: &GlobalArgs,
    dirs: AgentDirs,
    command: impl FnOnce(&AgentHandle) -> Result<T, Failure>,
) -> Result<T, Failure> {
    let standalone = Standalone::open_in(global, dirs, AgentRuntimeHost::default())?;
    let result = standalone.start().and_then(|agent| command(&agent));
    standalone.shutdown();
    result
}

/// Runs what `operation` makes of the Agent as a task of its runtime, where
/// every call into it runs, and waits for it.
pub(crate) fn block_on<T, E, F>(
    agent: &AgentHandle,
    operation: impl FnOnce(AgentHandle) -> F,
) -> Result<T, Failure>
where
    T: Send + 'static,
    E: ToString + Send + 'static,
    F: Future<Output = Result<T, E>> + Send + 'static,
{
    agent
        .runtime()
        .block_on(operation(agent.clone()))
        .map_err(|failure| Failure::new(failure.to_string()))?
        .map_err(|error| Failure::new(error.to_string()))
}

pub(crate) fn dirs(global: &GlobalArgs) -> Result<AgentDirs, Failure> {
    let mut dirs = AgentDirs::standalone().map_err(Failure::new)?;
    if let Some(data_dir) = &global.data_dir {
        dirs.data_dir = std::path::absolute(data_dir)
            .map_err(|error| Failure::new(format!("--data-dir {}: {error}", data_dir.display())))?;
    }
    Ok(dirs)
}

pub(crate) fn invocation_config(
    global: &GlobalArgs,
) -> Result<hanafubuki_agent::AgentConfig, Failure> {
    let cwd = match &global.cd {
        Some(cwd) => cwd.clone(),
        None => std::env::current_dir().map_err(|e| Failure::new(e.to_string()))?,
    };
    Ok(hanafubuki_agent::AgentConfig::layered(
        &dirs(global)?.config_dir,
        hanafubuki_agent::ConfigLayers {
            project: Some(AgentRuntime::standalone_project(&cwd).map_err(Failure::new)?),
            profile: global.profile.clone(),
            overrides: overrides(global)?,
        },
    ))
}

/// The `-c` overrides, then the flags that are keys of config.toml, so a
/// flag wins over `-c`.
pub(crate) fn overrides(global: &GlobalArgs) -> Result<ConfigOverrides, Failure> {
    let mut raw = global.overrides.clone();
    if let Some(mode) = global.permission_mode {
        raw.push(format!("permissionMode={}", mode.key_value()));
    }
    if let Some(level) = global.log_level {
        let level = format!("{level:?}").to_lowercase();
        raw.push(format!("logLevel={level}"));
    }
    if let Some(file) = global.instructions_file.as_ref() {
        let file = file.to_string_lossy();
        raw.push(format!("instructionsFile={}", toml_string(&file)));
    }
    ConfigOverrides::parse(&raw).map_err(Failure::usage)
}

/// `text` as a TOML basic string, so a path with a quote or backslash
/// survives being read as a key's value.
fn toml_string(text: &str) -> String {
    let escaped = text.replace('\\', "\\\\").replace('"', "\\\"");
    format!("\"{escaped}\"")
}

#[cfg(test)]
mod tests;
