//! Drive real detached daemons with a shared config and separate history directories.

use std::path::Path;
use std::process::{Command, Output};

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

#[test]
fn concurrent_starts_share_one_detached_process_per_instance() {
    // Keep the absolute AF_UNIX address below the platform's sun_path size.
    let root = tempfile::Builder::new().prefix("hd").tempdir().unwrap();
    #[cfg(windows)]
    if let Err(error) = hanafubuki_agent_local_socket::ensure_daemon_launcher() {
        assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
        let result = command(root.path(), "a", "start").output().unwrap();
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
    let mut start = command(root.path(), "a", "start");
    start.env("HANAFUBUKI_AGENT_STARTUP_TIMINGS", &measurements);
    let first = start
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let second = command(root.path(), "a", "start")
        .env("HANAFUBUKI_AGENT_STARTUP_TIMINGS", &measurements)
        .output()
        .unwrap();
    let pid_a = pid(&text(first.wait_with_output().unwrap()));
    assert_eq!(pid_a, pid(&text(second)));
    let measured = std::fs::read_to_string(measurements).unwrap();
    for stage in ["spawn", "recover", "listening"] {
        let count = measured
            .lines()
            .filter(|row| row.split_whitespace().last() == Some(stage))
            .count();
        assert_eq!(count, 1, "{measured}");
    }
    let incompatible = command(root.path(), "a", "start")
        .arg("--safe-mode")
        .output()
        .unwrap();
    assert!(!incompatible.status.success());
    assert!(String::from_utf8_lossy(&incompatible.stderr).contains("different --safe-mode"));
    let rebinding = command(root.path(), "a", "start")
        .args(["--thread-node", "another"])
        .output()
        .unwrap();
    assert!(!rebinding.status.success());
    assert!(String::from_utf8_lossy(&rebinding.stderr).contains("different --thread-node"));
    assert_eq!(
        pid_a,
        pid(&text(command(root.path(), "a", "status").output().unwrap()))
    );
    let pid_b = pid(&text(command(root.path(), "b", "start").output().unwrap()));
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
#[test]
fn daemon_socket_prints_the_path_status_reports() {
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
    text(command(root.path(), "a", "start").output().unwrap());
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
