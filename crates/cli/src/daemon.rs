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
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| Failure::new(format!("the runtime: {error}")))?;
    runtime
        .block_on(async move {
            match args.command {
                DaemonCommand::Start => start(global).await,
                DaemonCommand::Stop => stop().await,
                DaemonCommand::Restart => {
                    stop().await?;
                    start(global).await
                }
                DaemonCommand::Status => status().await,
            }
        })
        .map_err(Failure::new)
}

/// The path the daemon listens on.
pub(crate) fn socket_path() -> PathBuf {
    socket::default_socket_path()
}

async fn start(global: &crate::cli::GlobalArgs) -> Result<(), String> {
    if let Some(server) = probe().await {
        println!(
            "the daemon is already running at {} ({} {})",
            socket_path().display(),
            server.name,
            server.version
        );
        return Ok(());
    }
    let path = socket_path();
    let executable = std::env::current_exe()
        .map_err(|error| format!("this executable's path could not be read: {error}"))?;
    let mut child = tokio::process::Command::new(&executable);
    // A global flag comes before the subcommand, as it does on any command
    // line; the daemon then serves the same data this command does, since a
    // different data directory would be a different Agent's sessions.
    if let Some(data_dir) = &global.data_dir {
        child.arg("--data-dir").arg(data_dir);
    }
    child
        .arg("app-server")
        .arg("--transport")
        .arg("socket")
        .arg("--socket-path")
        .arg(&path)
        // The daemon outlives this command: nothing it writes reaches the
        // terminal the command was run from.
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(log_path())
                .map(std::process::Stdio::from)
                .unwrap_or_else(|_| std::process::Stdio::null()),
        );
    let spawned = child
        .spawn()
        .map_err(|error| format!("the daemon could not be started: {error}"))?;
    // Dropping the child hands it to the system: the daemon is not this
    // command's to wait for or to kill.
    drop(spawned);
    let deadline = tokio::time::Instant::now() + START_TIMEOUT;
    loop {
        if let Some(server) = probe().await {
            println!(
                "the daemon is listening at {} ({} {})",
                path.display(),
                server.name,
                server.version
            );
            return Ok(());
        }
        if tokio::time::Instant::now() >= deadline {
            return Err(format!(
                "the daemon did not answer at {} within {}s; its log is {}",
                path.display(),
                START_TIMEOUT.as_secs(),
                log_path().display()
            ));
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

async fn stop() -> Result<(), String> {
    let path = socket_path();
    let Some(mut stream) = connect(&path).await else {
        println!("no daemon is running at {}", path.display());
        return Ok(());
    };
    // `shutdown` is the peer's own close: it stops serving and lets a turn in
    // flight finish rather than being killed mid-step.
    let request = Frame::request(
        RequestId::Number(1),
        "shutdown",
        Some(serde_json::json!({})),
    );
    let line = request
        .to_line()
        .map_err(|error| format!("the request could not be written: {error}"))?;
    let _ = stream.write_all(line.as_bytes()).await;
    let _ = stream.flush().await;
    let _ = read_one(&mut stream, PROBE_TIMEOUT).await;
    // The server closes the socket as it goes; waiting for that is what makes
    // `stop` mean stopped rather than asked.
    let deadline = tokio::time::Instant::now() + PROBE_TIMEOUT;
    while tokio::time::Instant::now() < deadline {
        if connect(&path).await.is_none() {
            println!("the daemon at {} stopped", path.display());
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    Err(format!(
        "the daemon at {} did not stop within {}s",
        path.display(),
        PROBE_TIMEOUT.as_secs()
    ))
}

async fn status() -> Result<(), String> {
    let path = socket_path();
    match probe().await {
        Some(server) => {
            println!(
                "the daemon is listening at {} ({} {})",
                path.display(),
                server.name,
                server.version
            );
            Ok(())
        }
        None => {
            println!("no daemon is running at {}", path.display());
            Ok(())
        }
    }
}

/// What the daemon says it is, when one answers.
struct Server {
    name: String,
    version: String,
}

async fn probe() -> Option<Server> {
    let mut stream = connect(&socket_path()).await?;
    let request = Frame::request(
        RequestId::Number(1),
        "initialize",
        Some(serde_json::json!({ "cwd": ".", "protocolVersion": 1 })),
    );
    let line = request.to_line().ok()?;
    stream.write_all(line.as_bytes()).await.ok()?;
    stream.flush().await.ok()?;
    let answer = read_one(&mut stream, PROBE_TIMEOUT).await.ok()?;
    let info = answer.get("serverInfo")?;
    Some(Server {
        name: info.get("name")?.as_str()?.to_string(),
        version: info.get("version")?.as_str()?.to_string(),
    })
}

async fn connect(path: &std::path::Path) -> Option<UnixStream> {
    tokio::time::timeout(PROBE_TIMEOUT, UnixStream::connect(path))
        .await
        .ok()?
        .ok()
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

/// Where a daemon's own output goes, beside its socket's data.
fn log_path() -> PathBuf {
    socket_path().with_extension("log")
}
