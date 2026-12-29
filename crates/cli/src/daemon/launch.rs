//! A launch is serialized from the instance probe to the real handshake.
#[cfg(feature = "tui")]
use super::client_runtime;
use super::{
    check_options, launch_args, DaemonIdentity, Instance, Launch, PROTOCOL_VERSION, READY_PIPE,
};
use std::path::Path;
use std::time::Duration;
use tokio::io::AsyncReadExt;

/// How long `start` waits for the daemon it launched to answer.
const START_TIMEOUT: Duration = Duration::from_secs(30);

/// Discover and start the local server only when a terminal selects it.
#[cfg(feature = "tui")]
pub(crate) fn local_target(
    global: &crate::cli::GlobalArgs,
    mode: Launch,
    executable: Option<&Path>,
) -> Result<(hanafubuki_agent::RemoteConfig, DaemonIdentity), String> {
    client_runtime()
        .map_err(|failure| failure.message)?
        .block_on(terminal_target(global, mode, executable))
}

/// Discover and start the local server only when a terminal selects it.
#[cfg(feature = "tui")]
pub(crate) async fn terminal_target(
    global: &crate::cli::GlobalArgs,
    mode: Launch,
    executable: Option<&Path>,
) -> Result<(hanafubuki_agent::RemoteConfig, DaemonIdentity), String> {
    let mut launch = global.clone();
    launch.instructions_file = None;
    launch.add_dirs.clear();
    launch.permission_mode = None;
    let global = &launch;
    let instance = Instance::for_args(global).map_err(|failure| failure.message)?;
    hanafubuki_agent::startup_timings::mark("launch_lock_wait");
    let _lock = match mode {
        Launch::Restart { pid, force } => instance.stop_for_launch(Some(pid), force).await?,
        _ => instance.launch_lock().await?,
    };
    hanafubuki_agent::startup_timings::mark("launch_locked");
    let peer = instance.start(global, mode, executable).await?;
    Ok((
        hanafubuki_agent::RemoteConfig {
            mode: hanafubuki_agent::RemoteMode::Socket,
            url: instance.path.to_string_lossy().into_owned(),
            expected_instance: Some(instance.id),
            ..Default::default()
        },
        peer,
    ))
}
impl Instance {
    pub(super) async fn stop_for_launch(
        &self,
        pid: Option<u32>,
        force: bool,
    ) -> Result<std::fs::File, String> {
        // An existing graceful restart can hold the launch lock while waiting for work.
        if force {
            self.stop(pid, true).await?;
        }
        let lock = self.launch_lock().await?;
        if !force {
            self.stop(pid, false).await?;
        }
        Ok(lock)
    }

    pub(super) async fn launch_lock(&self) -> Result<std::fs::File, String> {
        #[cfg(unix)]
        hanafubuki_agent_local_socket::prepare_shared_daemon_socket_directory()
            .map_err(|e| e.to_string())?;
        #[cfg(windows)]
        {
            let parent = self.path.parent().ok_or("missing daemon directory")?;
            hanafubuki_agent_local_socket::prepare_private_socket_directory(parent)
                .await
                .map_err(|e| e.to_string())?;
        }
        let path = self.path.clone();
        let (launcher, child) = tokio::task::spawn_blocking(move || {
            let open = |extension: &str| {
                std::fs::OpenOptions::new()
                    .read(true)
                    .write(true)
                    .create(true)
                    .truncate(false)
                    .open(path.with_extension(extension))
            };
            std::io::Result::Ok((open("start.lock")?, open("boot.lock")?))
        })
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
        wait_for_lock(&launcher).await?;
        // A previous launcher may have exited before its child could listen.
        wait_for_lock(&child).await?;
        Ok(launcher)
    }

    pub(super) async fn start(
        &self,
        global: &crate::cli::GlobalArgs,
        launch: Launch,
        executable: Option<&Path>,
    ) -> Result<DaemonIdentity, String> {
        let announce = launch == Launch::Command;
        #[cfg(windows)]
        hanafubuki_agent_local_socket::ensure_daemon_launcher().map_err(|e| e.to_string())?;
        if let Some((_, info)) = self.connect().await? {
            // An incompatible peer can only be inspected or restarted. Its startup
            // option fingerprints need not use this CLI's configuration format.
            if info.protocol == PROTOCOL_VERSION || announce {
                check_options(global, &info.instance, launch == Launch::Resume)?;
            }
            if announce {
                println!(
                    "the daemon is already running at {} (pid {})",
                    self.path.display(),
                    info.instance.pid
                );
            }
            return Ok(info);
        }
        let executable = match executable {
            Some(path) => path.to_owned(),
            None => std::env::current_exe().map_err(|e| e.to_string())?,
        };
        let mut command = tokio::process::Command::new(executable);
        if !announce {
            command.env("HANAFUBUKI_TUI_LAUNCHED_DAEMON", "1");
        }
        launch_args(command.as_std_mut(), global);
        let log_path = self.path.with_extension("log");
        let log = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log_path)
            .map_err(|e| format!("daemon log {}: {e}", log_path.display()))?;
        command
            .arg("app-server")
            .arg("--transport")
            .arg("socket")
            .arg("--socket-path")
            .arg(&self.path)
            .stdin(std::process::Stdio::null())
            .env(READY_PIPE, "1")
            .stdout(std::process::Stdio::piped())
            .stderr(log);
        detach(&mut command);
        let mut history = crate::agent::HistoryProgress::start();
        hanafubuki_agent::startup_timings::mark("spawn");
        let mut child = command
            .spawn()
            .map_err(|e| format!("could not start daemon: {e}"))?;
        let mut ready = child.stdout.take();
        let mut deadline = tokio::time::Instant::now() + START_TIMEOUT;
        loop {
            // The byte only wakes the probe. An older binary may never write
            // one and a closed pipe must not turn the fallback into a spin.
            let mut exited = None;
            tokio::select! {
                byte = async { ready.as_mut()?.read_u8().await.ok() }, if ready.is_some() => {
                    ready = None;
                    if byte == Some(1) {
                        hanafubuki_agent::startup_timings::mark("daemon_ready");
                    }
                }
                status = child.wait() => {
                    exited = Some(status.map_err(|e| e.to_string())?);
                }
                () = tokio::time::sleep(Duration::from_millis(100)) => {}
            }
            if let Some((_, info)) = self.connect().await? {
                if info.protocol == PROTOCOL_VERSION || announce {
                    check_options(global, &info.instance, launch == Launch::Resume)?;
                }
                if announce {
                    println!(
                        "the daemon is listening at {} (pid {})",
                        self.path.display(),
                        info.instance.pid
                    );
                }
                return Ok(info);
            }
            if let Some(status) = exited {
                return Err(format!(
                    "daemon exited with {status}; see {}",
                    log_path.display()
                ));
            }
            if tokio::time::Instant::now() >= deadline {
                let storage = hanafubuki_agent::AgentStoragePaths::under(self.data_dir.clone());
                if !history.advanced(&storage) {
                    return Err(format!(
                        "daemon startup timed out at {}; see {}",
                        self.path.display(),
                        log_path.display()
                    ));
                }
                deadline = tokio::time::Instant::now() + START_TIMEOUT;
            }
        }
    }
}

// A blocking lock abandoned on a Tokio worker holds up runtime shutdown.
// Only competing launchers need to yield and retry.
async fn wait_for_lock(lock: &std::fs::File) -> Result<(), String> {
    loop {
        match lock.try_lock() {
            Ok(()) => return Ok(()),
            Err(std::fs::TryLockError::WouldBlock) => {
                tokio::time::sleep(Duration::from_millis(10)).await
            }
            Err(std::fs::TryLockError::Error(error)) => return Err(error.to_string()),
        }
    }
}

#[cfg(unix)]
fn detach(command: &mut tokio::process::Command) {
    // setsid is async-signal-safe and removes the controlling terminal before exec.
    unsafe {
        command.pre_exec(|| {
            if libc::setsid() < 0 {
                Err(std::io::Error::last_os_error())
            } else {
                Ok(())
            }
        });
    }
}
#[cfg(windows)]
fn detach(command: &mut tokio::process::Command) {
    use windows_sys::Win32::Foundation::{SetHandleInformation, HANDLE_FLAG_INHERIT};
    use windows_sys::Win32::System::Console::{
        GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE,
    };
    use windows_sys::Win32::System::Threading::{CREATE_NEW_PROCESS_GROUP, DETACHED_PROCESS};

    // Redirecting stdio selects the child's standard handles, but Windows can
    // still inherit the originals as extra handles and keep capture pipes open.
    // Rust duplicates any standard handles an explicitly inheriting spawn needs.
    for stream in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
        unsafe {
            SetHandleInformation(GetStdHandle(stream), HANDLE_FLAG_INHERIT, 0);
        }
    }
    command.creation_flags(CREATE_NEW_PROCESS_GROUP | DETACHED_PROCESS);
}
