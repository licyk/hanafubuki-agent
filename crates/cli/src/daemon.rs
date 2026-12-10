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

use std::path::PathBuf;
use std::time::Duration;

use hanafubuki_agent_app_server::transport::socket;
use hanafubuki_agent_app_server_protocol::frame::{Frame, LineDecoder};
use hanafubuki_agent_app_server_protocol::RequestId;
use hanafubuki_agent_local_socket::UnixStream;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::cli::{DaemonArgs, DaemonCommand};
use crate::exit::Failure;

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
                    let _lock = instance.launch_lock().await?;
                    if matches!(command, DaemonCommand::Stop | DaemonCommand::Restart) {
                        instance.stop().await?;
                    }
                    if matches!(command, DaemonCommand::Start | DaemonCommand::Restart) {
                        instance.start(global, Launch::Command).await?;
                    }
                    Ok(())
                }
            }
        })
        .map_err(Failure::new)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Launch {
    Command,
    #[cfg(feature = "tui")]
    Terminal,
    Resume,
}

struct Instance {
    id: String,
    path: PathBuf,
}

/// Discover and start the local server only when a terminal selects it.
#[cfg(feature = "tui")]
pub(crate) fn local_target(
    global: &crate::cli::GlobalArgs,
    resume: bool,
) -> Result<hanafubuki_agent::RemoteConfig, String> {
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
    runtime.block_on(async {
        let _lock = instance.launch_lock().await?;
        instance
            .start(
                global,
                if resume {
                    Launch::Resume
                } else {
                    Launch::Terminal
                },
            )
            .await
    })?;
    Ok(hanafubuki_agent::RemoteConfig {
        mode: hanafubuki_agent::RemoteMode::Socket,
        url: instance.path.to_string_lossy().into_owned(),
        expected_instance: Some(instance.id),
        ..Default::default()
    })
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
    let mut server_options = global.clone();
    server_options.add_dirs.clear();
    server_options.permission_mode = None;
    server_options.instructions_file = None;
    check_options(&server_options, &info, false).map_err(Failure::usage)?;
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

impl Instance {
    fn for_args(global: &crate::cli::GlobalArgs) -> Result<Self, Failure> {
        let dirs = crate::agent::dirs(global)?;
        let id = dirs.instance_id().map_err(Failure::new)?;
        let path = socket::instance_socket_path(&id).map_err(Failure::new)?;
        Ok(Self { id, path })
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
        let lock = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.path.with_extension("start.lock"))
            .map_err(|e| e.to_string())?;
        lock.lock().map_err(|e| e.to_string())?;
        Ok(lock)
    }

    async fn start(&self, global: &crate::cli::GlobalArgs, launch: Launch) -> Result<(), String> {
        let announce = launch == Launch::Command;
        #[cfg(windows)]
        hanafubuki_agent_local_socket::ensure_daemon_launcher().map_err(|e| e.to_string())?;
        if let Some((_, info)) = self.connect().await? {
            check_options(global, &info, launch == Launch::Resume)?;
            if announce {
                println!(
                    "the daemon is already running at {} (pid {})",
                    self.path.display(),
                    info.pid
                );
            }
            return Ok(());
        }
        let executable = std::env::current_exe().map_err(|e| e.to_string())?;
        let mut command = tokio::process::Command::new(executable);
        if !announce {
            command.env("HANAFUBUKI_TUI_LAUNCHED_DAEMON", "1");
        }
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
            .stdout(std::process::Stdio::null())
            .stderr(log);
        detach(&mut command);
        let mut child = command
            .spawn()
            .map_err(|e| format!("could not start daemon: {e}"))?;
        let deadline = tokio::time::Instant::now() + START_TIMEOUT;
        loop {
            if let Some((_, info)) = self.connect().await? {
                if announce {
                    println!(
                        "the daemon is listening at {} (pid {})",
                        self.path.display(),
                        info.pid
                    );
                }
                return Ok(());
            }
            if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
                return Err(format!(
                    "daemon exited with {status}; see {}",
                    log_path.display()
                ));
            }
            if tokio::time::Instant::now() >= deadline {
                return Err(format!(
                    "daemon startup timed out at {}; see {}",
                    self.path.display(),
                    log_path.display()
                ));
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    async fn stop(&self) -> Result<(), String> {
        let Some((mut stream, _)) = self.connect().await? else {
            println!("no daemon is running at {}", self.path.display());
            return Ok(());
        };
        let frame = Frame::request(
            RequestId::Number(2),
            "shutdown",
            Some(serde_json::json!({})),
        );
        send(&mut stream, frame).await?;
        // The process may close this connection before its final frame is flushed.
        drop(stream);
        // The socket binding is held until drain completes.
        let lock = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(self.path.with_added_extension("lock"))
            .map_err(|e| e.to_string())?;
        lock.lock().map_err(|e| e.to_string())?;
        println!("the daemon at {} stopped", self.path.display());
        Ok(())
    }

    async fn status(&self) -> Result<(), String> {
        match self.connect().await? {
            Some((_, info)) => println!(
                "the daemon is listening at {} (pid {})",
                self.path.display(),
                info.pid
            ),
            None => println!("no daemon is running at {}", self.path.display()),
        }
        Ok(())
    }

    async fn connect(
        &self,
    ) -> Result<
        Option<(
            UnixStream,
            hanafubuki_agent_app_server_protocol::payload::ServerInstance,
        )>,
        String,
    > {
        use hanafubuki_agent_app_server_protocol::{
            error::PROTOCOL_VERSION, payload::InitializeResult,
        };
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
        let frame = Frame::request(
            RequestId::Number(1),
            "initialize",
            Some(serde_json::json!({"protocolVersion":PROTOCOL_VERSION})),
        );
        send(&mut stream, frame).await?;
        let answer: InitializeResult =
            serde_json::from_value(read_one(&mut stream, PROBE_TIMEOUT).await?)
                .map_err(|e| e.to_string())?;
        let info = answer
            .instance
            .ok_or("the daemon did not identify its instance")?;
        if answer.protocol_version != PROTOCOL_VERSION || info.id != self.id {
            return Err(format!(
                "unexpected daemon instance or protocol at {}",
                self.path.display()
            ));
        }
        Ok(Some((stream, info)))
    }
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

/// One answer frame's `result`, from the first message that decodes.
async fn read_one(stream: &mut UnixStream, timeout: Duration) -> Result<serde_json::Value, String> {
    let deadline = tokio::time::Instant::now() + timeout;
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
                if let Frame::Response { result, .. } = frame {
                    return result.ok_or_else(|| "the daemon refused the request".to_string());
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
