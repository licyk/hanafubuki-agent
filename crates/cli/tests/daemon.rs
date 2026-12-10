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
    let mut start = command(root.path(), "a", "start");
    let first = start
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let second = command(root.path(), "a", "start").output().unwrap();
    let pid_a = pid(&text(first.wait_with_output().unwrap()));
    assert_eq!(pid_a, pid(&text(second)));
    let incompatible = command(root.path(), "a", "start")
        .arg("--safe-mode")
        .output()
        .unwrap();
    assert!(!incompatible.status.success());
    assert!(String::from_utf8_lossy(&incompatible.stderr).contains("different --safe-mode"));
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
