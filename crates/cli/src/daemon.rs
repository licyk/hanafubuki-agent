//! `daemon`: one app-server on this machine, reached at its control socket.
//!
//! A host that wants the Agent does not start it: it connects to the daemon,
//! which outlives any one connection and keeps a turn running while the host
//! that started it is gone. `start` is idempotent, `stop` asks rather than
//! signals, and `status` is one `initialize` over the socket.
//!
//! The socket is the only channel. Its directory is this user's alone
//! (`hanafubuki_agent_local_socket::prepare_private_socket_directory`), which
//! is the access control — a daemon needs no token because nothing but this
//! user can reach the path.

use std::path::{Path, PathBuf};
use std::time::Duration;

use hanafubuki_agent_app_server::transport::socket;
use hanafubuki_agent_app_server_protocol::frame::{Frame, LineDecoder};
use hanafubuki_agent_app_server_protocol::{
    error::{advertised_protocol, RpcError, PROTOCOL_VERSION},
    payload::{InitializeResult, ServerInstance},
    RequestId,
};
use hanafubuki_agent_local_socket::UnixStream;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::cli::{DaemonArgs, DaemonCommand};
use crate::exit::Failure;

/// Consumed by a socket child before starting the runtime or any tools.
pub(crate) const READY_PIPE: &str = "HANAFUBUKI_AGENT_DAEMON_READY_PIPE";

/// How long a daemon is given to answer one `initialize`.
const PROBE_TIMEOUT: Duration = Duration::from_secs(10);
/// How long `start` waits for the daemon it launched to answer.
const START_TIMEOUT: Duration = Duration::from_secs(30);

pub(crate) fn run(global: &crate::cli::GlobalArgs, args: DaemonArgs) -> Result<(), Failure> {
    let instance = Instance::for_args(global)?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| Failure::new(e.to_string()))?;
    runtime
        .block_on(async {
            match args.command {
                DaemonCommand::Status => instance.status().await,
                command => {
                    let _lock = match command {
                        DaemonCommand::Restart { force } => {
                            instance.stop_for_launch(None, force).await?
                        }
                        DaemonCommand::Stop => instance.stop_for_launch(None, false).await?,
                        _ => instance.launch_lock().await?,
                    };
                    if !matches!(command, DaemonCommand::Stop) {
                        instance.start(global, Launch::Command, None).await?;
                    }
                    Ok(())
                }
            }
        })
        .map_err(Failure::new)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Launch {
    #[cfg(feature = "tui")]
    Restart {
        pid: u32,
        force: bool,
    },
    Command,
    #[cfg(feature = "tui")]
    Terminal,
    Resume,
}

struct Instance {
    id: String,
    path: PathBuf,
    data_dir: PathBuf,
}

pub(crate) struct DaemonIdentity {
    pub(crate) instance: ServerInstance,
    pub(crate) version: String,
    pub(crate) protocol: u32,
}

/// Discover and start the local server only when a terminal selects it.
#[cfg(feature = "tui")]
pub(crate) fn local_target(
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
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    let peer = runtime.block_on(async {
        hanafubuki_agent::startup_timings::mark("launch_lock_wait");
        let _lock = match mode {
            Launch::Restart { pid, force } => instance.stop_for_launch(Some(pid), force).await?,
            _ => instance.launch_lock().await?,
        };
        hanafubuki_agent::startup_timings::mark("launch_locked");
        instance.start(global, mode, executable).await
    })?;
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
/// The running daemon for this invocation. Headless commands retain their embedded
/// host when that workspace has no server.
pub(crate) async fn running_target(
    global: &crate::cli::GlobalArgs,
) -> Result<Option<hanafubuki_agent::RemoteConfig>, Failure> {
    let instance = Instance::for_args(global)?;
    let Some((_, info)) = instance.connect().await.map_err(Failure::new)? else {
        return Ok(None);
    };
    if info.protocol != PROTOCOL_VERSION {
        return Err(Failure::usage(format!(
            "Local daemon {} uses protocol {}; CLI {} requires protocol {PROTOCOL_VERSION}. Open the TUI to review the daemon restart.",
            info.version, info.protocol, env!("CARGO_PKG_VERSION")
        )));
    }
    let mut server_options = global.clone();
    server_options.add_dirs.clear();
    server_options.permission_mode = None;
    server_options.instructions_file = None;
    check_options(&server_options, &info.instance, false).map_err(Failure::usage)?;
    Ok(Some(hanafubuki_agent::RemoteConfig {
        mode: hanafubuki_agent::RemoteMode::Socket,
        url: instance.path.to_string_lossy().into_owned(),
        expected_instance: Some(instance.id),
        ..Default::default()
    }))
}

pub(crate) fn client_runtime() -> Result<tokio::runtime::Runtime, Failure> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| Failure::new(e.to_string()))
}

/// Arguments shared by daemon startup and reopening the TUI after an update.
pub(crate) fn launch_args(command: &mut std::process::Command, global: &crate::cli::GlobalArgs) {
    if let Some(dir) = &global.data_dir {
        command.arg("--data-dir").arg(dir);
    }
    if let Some(profile) = &global.profile {
        command.arg("--profile").arg(profile);
    }
    for setting in &global.overrides {
        command.arg("--config").arg(setting);
    }
    if let Some(level) = global.log_level {
        command
            .arg("--log-level")
            .arg(format!("{level:?}").to_lowercase());
    }
    if let Some(mode) = global.permission_mode {
        use clap::ValueEnum;
        command
            .arg("--permission-mode")
            .arg(mode.to_possible_value().unwrap().get_name());
    }
    if let Some(dir) = &global.cd {
        command.arg("--cd").arg(dir);
    }
    for dir in &global.add_dirs {
        command.arg("--add-dir").arg(dir);
    }
    if let Some(file) = &global.instructions_file {
        command.arg("--instructions-file").arg(file);
    }
    if global.safe_mode {
        command.arg("--safe-mode");
    }
}

impl Instance {
    fn for_args(global: &crate::cli::GlobalArgs) -> Result<Self, Failure> {
        let dirs = crate::agent::dirs(global)?;
        let id = dirs.instance_id().map_err(Failure::new)?;
        let path = socket::instance_socket_path(&id).map_err(Failure::new)?;
        Ok(Self {
            id,
            path,
            data_dir: dirs.data_dir,
        })
    }
    async fn stop_for_launch(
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

    async fn launch_lock(&self) -> Result<std::fs::File, String> {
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
        let path = self.path.with_extension("start.lock");
        tokio::task::spawn_blocking(move || {
            let lock = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .create(true)
                .truncate(false)
                .open(path)?;
            lock.lock()?;
            Ok::<_, std::io::Error>(lock)
        })
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
    }

    async fn start(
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
            tokio::select! {
                byte = async { ready.as_mut()?.read_u8().await.ok() }, if ready.is_some() => {
                    ready = None;
                    if byte == Some(1) {
                        hanafubuki_agent::startup_timings::mark("daemon_ready");
                    }
                }
                status = child.wait() => {
                    let status = status.map_err(|e| e.to_string())?;
                    return Err(format!("daemon exited with {status}; see {}", log_path.display()));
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

    async fn stop(&self, confirmed_pid: Option<u32>, force: bool) -> Result<(), String> {
        let Some((mut stream, info)) = self.connect().await? else {
            if confirmed_pid.is_none() {
                println!("no daemon is running at {}", self.path.display());
            }
            return Ok(());
        };
        if confirmed_pid.is_some_and(|pid| pid != info.instance.pid) {
            return Ok(());
        }
        let frame = Frame::request(
            RequestId::Number(2),
            if force {
                hanafubuki_agent_app_server_protocol::method::METHOD_DAEMON_FORCE_SHUTDOWN
            } else {
                "shutdown"
            },
            Some(serde_json::json!({})),
        );
        send(&mut stream, frame).await?;
        if force {
            if let Err(error) = response(&mut stream).await? {
                if error.code != hanafubuki_agent_app_server_protocol::error::METHOD_NOT_FOUND {
                    return Err(error.message);
                }
                interrupt_legacy(&stream, info.instance.pid)
                    .map_err(|e| format!("cannot interrupt the old daemon: {e}"))?;
            }
        }
        drop(stream);
        // A pre-0.21.4 server can release the binding while it still owns
        // the sessions the new server needs to recover.
        let path = self.path.with_added_extension("lock");
        let storage = hanafubuki_agent::AgentStoragePaths::under(self.data_dir.clone());
        tokio::task::spawn_blocking(move || {
            let lock = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(path)
                .map_err(|e| e.to_string())?;
            lock.lock().map_err(|e| e.to_string())?;
            hanafubuki_agent::AgentStartMarker::wait_for_daemon_shutdown(
                &storage.start_marker_file,
                info.instance.pid,
            )
            .map_err(|e| format!("cannot wait for the old daemon to release its sessions: {e}"))
        })
        .await
        .map_err(|e| e.to_string())??;
        if confirmed_pid.is_none() {
            println!("the daemon at {} stopped", self.path.display());
        }
        Ok(())
    }

    async fn status(&self) -> Result<(), String> {
        match self.connect().await? {
            Some((_, info)) => println!(
                "the daemon is listening at {} (pid {})",
                self.path.display(),
                info.instance.pid
            ),
            None => println!("no daemon is running at {}", self.path.display()),
        }
        Ok(())
    }

    async fn connect(&self) -> Result<Option<(UnixStream, DaemonIdentity)>, String> {
        use std::io::ErrorKind;
        let mut stream =
            match tokio::time::timeout(PROBE_TIMEOUT, UnixStream::connect_private(&self.path))
                .await
                .map_err(|_| "daemon connection timed out")?
            {
                Ok(stream) => stream,
                Err(error)
                    if matches!(
                        error.kind(),
                        ErrorKind::NotFound | ErrorKind::ConnectionRefused
                    ) =>
                {
                    return Ok(None)
                }
                Err(error) => {
                    return Err(format!("daemon socket {}: {error}", self.path.display()))
                }
            };
        // On protocol mismatch use the advertised version only for this private
        // management socket's identity and shutdown. Session clients negotiate separately.
        let (answer, protocol) = match initialize(&mut stream, PROTOCOL_VERSION).await? {
            Ok(answer) => (answer, PROTOCOL_VERSION),
            Err(error) => {
                let version = advertised_protocol(Some(error.code), error.data.as_ref())
                    .ok_or(error.message)?;
                (
                    initialize(&mut stream, version)
                        .await?
                        .map_err(|e| e.message)?,
                    version,
                )
            }
        };
        let instance = answer
            .instance
            .ok_or("the daemon did not identify its instance")?;
        if answer.protocol_version != protocol || instance.id != self.id {
            return Err(format!(
                "unexpected daemon instance or protocol at {}",
                self.path.display()
            ));
        }
        hanafubuki_agent::startup_timings::mark("instance");
        Ok(Some((
            stream,
            DaemonIdentity {
                instance,
                version: answer.server_info.version,
                protocol,
            },
        )))
    }
}

// Older daemons only drain. Never signal a PID based on a handshake alone.
fn interrupt_legacy(stream: &UnixStream, pid: u32) -> std::io::Result<()> {
    if pid <= 1 || pid == std::process::id() || stream.peer_pid()? != pid {
        return Err(std::io::Error::other(
            "daemon PID does not match the socket peer",
        ));
    }
    #[cfg(unix)]
    if unsafe { libc::kill(pid as libc::pid_t, libc::SIGTERM) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
        use windows_sys::Win32::System::Threading::{
            OpenProcess, TerminateProcess, PROCESS_TERMINATE,
        };
        let raw = unsafe { OpenProcess(PROCESS_TERMINATE, 0, pid) };
        if raw.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        let process = unsafe { OwnedHandle::from_raw_handle(raw) };
        if unsafe { TerminateProcess(process.as_raw_handle(), 1) } == 0 {
            return Err(std::io::Error::last_os_error());
        }
    }
    Ok(())
}

async fn send(stream: &mut UnixStream, frame: Frame) -> Result<(), String> {
    let line = frame.to_line().map_err(|e| e.to_string())?;
    stream
        .write_all(line.as_bytes())
        .await
        .map_err(|e| e.to_string())?;
    stream.flush().await.map_err(|e| e.to_string())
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
    use windows_sys::Win32::System::Threading::{CREATE_NEW_PROCESS_GROUP, DETACHED_PROCESS};
    command.creation_flags(CREATE_NEW_PROCESS_GROUP | DETACHED_PROCESS);
}

async fn initialize(
    stream: &mut UnixStream,
    protocol: u32,
) -> Result<Result<InitializeResult, RpcError>, String> {
    let frame = Frame::request(
        RequestId::Number(1),
        "initialize",
        Some(serde_json::json!({"protocolVersion":protocol})),
    );
    send(stream, frame).await?;
    match response(stream).await? {
        Ok(value) => serde_json::from_value(value)
            .map(Ok)
            .map_err(|e| e.to_string()),
        Err(error) => Ok(Err(error)),
    }
}

async fn response(stream: &mut UnixStream) -> Result<Result<serde_json::Value, RpcError>, String> {
    let deadline = tokio::time::Instant::now() + PROBE_TIMEOUT;
    let mut decoder = LineDecoder::new();
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        if let Ok(read) = tokio::time::timeout_at(deadline, stream.read(&mut buffer)).await {
            let read = read.map_err(|error| format!("the socket could not be read: {error}"))?;
            if read == 0 {
                return Err("the daemon closed the socket".to_string());
            }
            let (frames, _skipped) = decoder.push(&buffer[..read]);
            for frame in frames {
                if let Frame::Response { result, error, .. } = frame {
                    if let Some(error) = error {
                        return Ok(Err(error));
                    }
                    return Ok(Ok(result.ok_or("the daemon answered without a result")?));
                }
            }
        } else {
            return Err("the daemon did not answer".to_string());
        }
    }
}

fn check_options(
    global: &crate::cli::GlobalArgs,
    info: &hanafubuki_agent_app_server_protocol::payload::ServerInstance,
    resume: bool,
) -> Result<(), String> {
    let options = startup_options(global)?;
    for (key, value) in &options {
        if info.startup_options.get(key) != Some(value) {
            return Err(format!("daemon {} is already running with different {key}; run daemon restart with the requested options",info.pid));
        }
    }
    if !resume && info.startup_options.contains_key("terminalLaunch") {
        for key in ["--profile", "--config"] {
            if info.startup_options.get(key) != options.get(key) {
                return Err(format!("daemon {} uses a previous terminal's {key}; restart it with this invocation's configuration",info.pid));
            }
        }
    }
    Ok(())
}

/// Compare only options explicitly supplied by the attaching client. Values may contain secrets.
pub(crate) fn startup_options(
    global: &crate::cli::GlobalArgs,
) -> Result<std::collections::BTreeMap<String, String>, String> {
    use sha2::{Digest, Sha256};
    let mut options = std::collections::BTreeMap::new();
    let mut record = |name: &str, values: Vec<String>| {
        let mut digest = Sha256::new();
        for v in values {
            digest.update((v.len() as u64).to_be_bytes());
            digest.update(v);
        }
        options.insert(
            name.to_string(),
            digest
                .finalize()
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect(),
        );
    };
    let config = crate::agent::invocation_config(global).map_err(|e| e.message)?;
    let project = config
        .layer_sources()?
        .into_iter()
        .find_map(|source| match source {
            hanafubuki_agent::ConfigLayerSource::Project {
                path,
                trusted: true,
            } => Some(path),
            _ => None,
        });
    let identity = project.map(|path| {
        hanafubuki_agent::PathKey::of(&path)
            .digest_bytes()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    });
    record(
        "trusted project configuration",
        identity.into_iter().collect(),
    );
    if let Some(profile) = &global.profile {
        record("--profile", vec![profile.clone()]);
    }
    if !global.overrides.is_empty() {
        record("--config", global.overrides.clone());
    }
    if global.safe_mode {
        record("--safe-mode", vec!["true".into()]);
    }
    if let Some(level) = global.log_level {
        record("--log-level", vec![format!("{level:?}")]);
    }
    if let Some(path) = &global.instructions_file {
        record(
            "--instructions-file",
            vec![std::path::absolute(path)
                .unwrap_or_else(|_| path.clone())
                .to_string_lossy()
                .into_owned()],
        );
    }
    if let Some(mode) = global.permission_mode {
        record("--permission-mode", vec![mode.key_value().into()]);
    }
    Ok(options)
}
