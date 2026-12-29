//! Drive real detached daemons with a shared config and separate history directories.

use std::path::Path;
use std::process::{Command, Output};
use std::time::Duration;

fn command(directory: &Path, data: &str, action: &str) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_hanafubuki-agent"));
    command
        .env("HANAFUBUKI_AGENT_HOME", directory.join("config"))
        .env("XDG_RUNTIME_DIR", directory)
        .arg("--data-dir")
        .arg(directory.join(data))
        .arg("daemon")
        .arg(action);
    command
}

fn text(output: Output) -> String {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

async fn start(command: Command) -> Output {
    let mut command = tokio::process::Command::from(command);
    command.kill_on_drop(true);
    // Include pipe EOF in the deadline: a detached daemon retaining a write
    // handle can keep output capture waiting after the launcher itself exits.
    tokio::time::timeout(Duration::from_secs(45), command.output())
        .await
        .expect("daemon start did not exit and close its output pipes")
        .expect("could not run daemon start")
}

fn pid(report: &str) -> u32 {
    report
        .trim()
        .rsplit_once("(pid ")
        .unwrap()
        .1
        .trim_end_matches(')')
        .parse()
        .unwrap()
}

#[tokio::test]
async fn concurrent_starts_share_one_detached_process_per_instance() {
    // Keep the absolute AF_UNIX address below the platform's sun_path size.
    let root = tempfile::Builder::new().prefix("hd").tempdir().unwrap();
    #[cfg(windows)]
    if let Err(error) = hanafubuki_agent_local_socket::ensure_daemon_launcher() {
        assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
        let result = start(command(root.path(), "a", "start")).await;
        assert!(!result.status.success());
        assert!(String::from_utf8_lossy(&result.stderr).contains("non-elevated"));
        return;
    }
    struct Cleanup<'a>(&'a Path);
    impl Drop for Cleanup<'_> {
        fn drop(&mut self) {
            for data in ["a", "b"] {
                let _ = command(self.0, data, "stop").output();
            }
        }
    }
    let _cleanup = Cleanup(root.path());
    let measurements = root.path().join("timings");
    std::fs::File::create(&measurements).unwrap();
    let mut first = command(root.path(), "a", "start");
    let mut second = command(root.path(), "a", "start");
    first.env("HANAFUBUKI_AGENT_STARTUP_TIMINGS", &measurements);
    second.env("HANAFUBUKI_AGENT_STARTUP_TIMINGS", &measurements);
    let (first, second) = tokio::join!(start(first), start(second));
    let pid_a = pid(&text(first));
    assert_eq!(pid_a, pid(&text(second)));
    let measured = std::fs::read_to_string(measurements).unwrap();
    for stage in ["spawn", "recover", "listening"] {
        let count = measured
            .lines()
            .filter(|row| row.split_whitespace().last() == Some(stage))
            .count();
        assert_eq!(count, 1, "{measured}");
    }
    let mut incompatible = command(root.path(), "a", "start");
    incompatible.arg("--safe-mode");
    let incompatible = start(incompatible).await;
    assert!(!incompatible.status.success());
    assert!(String::from_utf8_lossy(&incompatible.stderr).contains("different --safe-mode"));
    let mut rebinding = command(root.path(), "a", "start");
    rebinding.args(["--thread-node", "another"]);
    let rebinding = start(rebinding).await;
    assert!(!rebinding.status.success());
    assert!(String::from_utf8_lossy(&rebinding.stderr).contains("different --thread-node"));
    assert_eq!(
        pid_a,
        pid(&text(command(root.path(), "a", "status").output().unwrap()))
    );
    let pid_b = pid(&text(start(command(root.path(), "b", "start")).await));
    assert_ne!(pid_a, pid_b);
    #[cfg(unix)]
    assert_eq!(unsafe { libc::getsid(pid_a as _) }, pid_a as i32);
    text(command(root.path(), "a", "stop").output().unwrap());
    assert!(text(command(root.path(), "a", "status").output().unwrap()).contains("no daemon"));
    assert_eq!(
        pid_b,
        pid(&text(command(root.path(), "b", "status").output().unwrap()))
    );
}

#[test]
fn a_socket_child_keeps_serving_when_the_launch_pipe_is_closed() {
    use std::process::Stdio;
    use std::time::{Duration, Instant};
    #[cfg(windows)]
    if hanafubuki_agent_local_socket::ensure_daemon_launcher().is_err() {
        return;
    }
    let root = tempfile::Builder::new().prefix("hd").tempdir().unwrap();
    let mut server = Command::new(env!("CARGO_BIN_EXE_hanafubuki-agent"))
        .env("HANAFUBUKI_AGENT_HOME", root.path().join("config"))
        .env("XDG_RUNTIME_DIR", root.path())
        .env("HANAFUBUKI_AGENT_DAEMON_READY_PIPE", "1")
        .arg("--data-dir")
        .arg(root.path().join("a"))
        .args(["app-server", "--transport", "socket"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    drop(server.stdout.take());
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let output = command(root.path(), "a", "status").output().unwrap();
        if output.status.success() && String::from_utf8_lossy(&output.stdout).contains("(pid ") {
            let stopping = command(root.path(), "a", "stop").output().unwrap();
            text(stopping);
            assert!(server.wait().unwrap().success());
            assert_eq!(pid(&text(output)), server.id());
            break;
        }
        if server.try_wait().unwrap().is_some() || Instant::now() >= deadline {
            let _ = server.kill();
            let _ = server.wait();
            panic!("the server did not survive the launcher: {output:?}");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// `daemon socket` prints the control socket's path on one line, the same
/// path `daemon status` reports, whether or not the daemon is running.
#[tokio::test]
async fn daemon_socket_prints_the_path_status_reports() {
    let root = tempfile::Builder::new().prefix("hs").tempdir().unwrap();
    let printed = text(command(root.path(), "a", "socket").output().unwrap());
    let path = printed.trim();
    assert_eq!(printed.lines().count(), 1, "{printed:?}");
    assert!(path.ends_with(".sock"), "{path}");

    // On Windows an elevated token cannot start (or connect to) a daemon:
    // the path is still printed without one.
    #[cfg(windows)]
    if let Err(error) = hanafubuki_agent_local_socket::ensure_daemon_launcher() {
        assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
        return;
    }
    struct Cleanup<'a>(&'a Path);
    impl Drop for Cleanup<'_> {
        fn drop(&mut self) {
            let _ = command(self.0, "a", "stop").output();
        }
    }
    let _cleanup = Cleanup(root.path());
    text(start(command(root.path(), "a", "start")).await);
    let status = text(command(root.path(), "a", "status").output().unwrap());
    assert!(
        status.contains(&format!("listening at {path} ")),
        "{status}"
    );
    assert_eq!(
        text(command(root.path(), "a", "socket").output().unwrap()),
        printed
    );
}

/// The daemon the terminal launches serves this machine on its socket; with
/// `[appServer] remoteListen` set it also serves the agent over WebSocket, so
/// a peer on a tailnet can drive it without a second `app-server` process.
#[test]
fn a_daemon_serves_remote_listeners_with_the_configured_token() {
    use std::net::TcpListener;
    use std::process::Stdio;
    use std::time::{Duration, Instant};

    #[cfg(windows)]
    if hanafubuki_agent_local_socket::ensure_daemon_launcher().is_err() {
        return;
    }
    let root = tempfile::Builder::new().prefix("hr").tempdir().unwrap();
    let config_dir = root.path().join("config");
    std::fs::create_dir_all(&config_dir).unwrap();
    // A loopback port picked by the OS: the listener must bind, and nothing
    // outside this test competes for it.
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let address = format!("127.0.0.1:{port}");
    std::fs::write(
        config_dir.join("config.toml"),
        format!("[appServer]\nremoteListen = [\"{address}\"]\nremoteToken = \"test-token\"\n"),
    )
    .unwrap();

    let mut server = Command::new(env!("CARGO_BIN_EXE_hanafubuki-agent"))
        .env("HANAFUBUKI_AGENT_HOME", &config_dir)
        .env("XDG_RUNTIME_DIR", root.path())
        .env("HANAFUBUKI_AGENT_DAEMON_READY_PIPE", "1")
        .arg("--data-dir")
        .arg(root.path().join("a"))
        .args(["app-server", "--transport", "socket"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    drop(server.stdout.take());

    struct Cleanup<'a>(&'a Path);
    impl Drop for Cleanup<'_> {
        fn drop(&mut self) {
            let _ = command(self.0, "a", "stop").output();
        }
    }
    let _cleanup = Cleanup(root.path());

    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if server.try_wait().unwrap().is_some() || Instant::now() >= deadline {
            let _ = server.kill();
            let _ = server.wait();
            panic!("the daemon did not open its remote listener");
        }
        // The socket probe says the daemon is listening; only then is the
        // remote listener expected to accept.
        let probe = std::net::TcpStream::connect(&address);
        if probe.is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }

    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let served = runtime.block_on(async {
        let client = hanafubuki_agent_app_server_client::RemoteAgentService::rejecting(
            hanafubuki_agent_app_server_client::RemoteConfig {
                mode: hanafubuki_agent_app_server_client::RemoteMode::Direct,
                url: format!("ws://{address}"),
                token: Some("test-token".to_string()),
                ..Default::default()
            },
            Default::default(),
        );
        client.connect().await.map(|connection| connection.server)
    });
    match served {
        Ok(server) => assert_eq!(server.name, "hanafubuki-agent"),
        Err(error) => panic!("the remote listener did not serve the agent: {error}"),
    }
}

/// With no `remoteToken` configured, the daemon generates one on first use
/// and keeps it in the data directory, readable by this user alone.
#[test]
fn a_daemon_generates_a_remote_token_when_none_is_configured() {
    use std::net::TcpListener;
    use std::process::Stdio;
    use std::time::{Duration, Instant};

    #[cfg(windows)]
    if hanafubuki_agent_local_socket::ensure_daemon_launcher().is_err() {
        return;
    }
    let root = tempfile::Builder::new().prefix("ht").tempdir().unwrap();
    let config_dir = root.path().join("config");
    std::fs::create_dir_all(&config_dir).unwrap();
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let address = format!("127.0.0.1:{port}");
    std::fs::write(
        config_dir.join("config.toml"),
        format!("[appServer]\nremoteListen = [\"{address}\"]\n"),
    )
    .unwrap();
    let data_dir = root.path().join("a");

    let mut server = Command::new(env!("CARGO_BIN_EXE_hanafubuki-agent"))
        .env("HANAFUBUKI_AGENT_HOME", &config_dir)
        .env("XDG_RUNTIME_DIR", root.path())
        .env("HANAFUBUKI_AGENT_DAEMON_READY_PIPE", "1")
        .arg("--data-dir")
        .arg(&data_dir)
        .args(["app-server", "--transport", "socket"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    drop(server.stdout.take());

    struct Cleanup<'a>(&'a Path);
    impl Drop for Cleanup<'_> {
        fn drop(&mut self) {
            let _ = command(self.0, "a", "stop").output();
        }
    }
    let _cleanup = Cleanup(root.path());

    let token_path = data_dir.join("app-server-remote.token");
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        if token_path.exists() {
            break;
        }
        if server.try_wait().unwrap().is_some() || Instant::now() >= deadline {
            let _ = server.kill();
            let _ = server.wait();
            panic!("the daemon did not generate the remote token");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let token = std::fs::read_to_string(&token_path).unwrap();
    assert_eq!(token.trim().len(), 64, "{token:?}");
    assert!(token.trim().chars().all(|c| c.is_ascii_hexdigit()));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&token_path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }
    // The generated token is the one the listener checks.
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let served = runtime.block_on(async {
        let client = hanafubuki_agent_app_server_client::RemoteAgentService::rejecting(
            hanafubuki_agent_app_server_client::RemoteConfig {
                mode: hanafubuki_agent_app_server_client::RemoteMode::Direct,
                url: format!("ws://{address}"),
                token: Some(token.trim().to_string()),
                ..Default::default()
            },
            Default::default(),
        );
        client.connect().await.map(|connection| connection.server)
    });
    assert!(
        served.is_ok(),
        "the generated token was not accepted: {served:?}"
    );
}
