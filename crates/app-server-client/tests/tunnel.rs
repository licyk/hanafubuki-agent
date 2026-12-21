//! The `tunnel` mode: the SSH forward it runs, the state machine around it,
//! and the connection made through it. A shell script stands in for ssh, so
//! nothing here needs an ssh server; what stands in for the forward's own
//! listener is the test's, on the port the script is told to serve.
//!
//! The fixtures are written once for the suite, before any test forks a
//! child: a script that is exec'd while a handle to it is open elsewhere fails
//! with `ETXTBSY`, and every child a test forks inherits whatever is open.
#![cfg(unix)]

mod support;

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use hanafubuki_agent_app_server_client::{
    RemoteAgentService, RemoteConfig, RemoteMode, TunnelPhase,
};
use hanafubuki_agent_foundation::cancellation::CancellationToken;

/// The directory the scripts are written in, created once for the suite.
///
/// Every script the suite runs is written here before the first test forks a
/// child, which is why it is one initialization rather than a write per test:
/// a child inherits whatever handles its parent holds, so a script written
/// while any test forks is briefly unrunnable (`ETXTBSY`).
fn fixtures() -> &'static Path {
    static DIRECTORY: OnceLock<PathBuf> = OnceLock::new();
    DIRECTORY
        .get_or_init(|| {
            let directory =
                std::env::temp_dir().join(format!("hana-remote-tunnel-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&directory);
            std::fs::create_dir_all(&directory).expect("a fixture directory");
            for name in HOLDING {
                let starts = directory.join(format!("{name}.starts"));
                write_script(
                    &directory,
                    name,
                    // Records what it was run with, then holds the forward a
                    // real `ssh -N` would hold.
                    &format!(
                        "echo \"$@\" >> '{}'\nexec sleep 60",
                        starts.to_string_lossy()
                    ),
                );
            }
            write_script(&directory, "exits-at-once", "exit 255");
            // A resolve of `tunnel:default`: the resolve command prints the
            // socket path on its one line; the forward call records its
            // arguments and holds as `ssh -N` does.
            write_script(
                &directory,
                "resolve",
                &format!(
                    "last=\"\"\nfor arg in \"$@\"; do last=\"$arg\"; done\n\
                     if [ \"$last\" = \"hanafubuki-agent daemon socket\" ]; then\n\
                     \techo /tmp/fake-daemon.sock\n\
                     \texit 0\n\
                     fi\n\
                     echo \"$@\" >> '{}'\n\
                     exec sleep 60",
                    directory.join("resolve.starts").to_string_lossy()
                ),
            );
            write_script(
                &directory,
                "exec-last",
                "last=\"\"\nfor arg in \"$@\"; do last=\"$arg\"; done\n\
                 exec sh -c \"$last\"",
            );
            directory
        })
        .as_path()
}

/// The scripts that hold their forward open, and so record a start.
const HOLDING: [&str; 9] = [
    "arguments",
    // Its own script, so its log is its own: two tests writing one file can
    // interleave, and then neither can assert cleanly.
    "destination",
    "picked-port",
    "never-listens",
    "path",
    "end-to-end",
    "idle",
    "stop",
    "resolve",
];

fn write_script(directory: &Path, name: &str, body: &str) {
    let path = directory.join(name);
    std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).expect("a fixture script");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700))
        .expect("an executable fixture");
}

/// The script named `name`, which the configuration's `tunnelSsh` names.
fn script(name: &str) -> String {
    let path = fixtures().join(name);
    assert!(
        path.is_file(),
        "the fixture script {name} was never written"
    );
    path.to_string_lossy().into_owned()
}

/// The arguments the `starts` script was run with, one entry per start.
async fn starts(name: &str) -> Vec<String> {
    let path = fixtures().join(format!("{name}.starts"));
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Ok(text) = std::fs::read_to_string(&path) {
                if text.ends_with('\n') {
                    return text.lines().map(str::to_string).collect();
                }
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the SSH child recorded its arguments")
}

/// A peer on a loopback port, and the port it listens on.
async fn peer() -> (u16, support::Script) {
    let (address, script) = support::start_peer().await;
    (address.port(), script)
}

/// A service in the `tunnel` mode whose forward is the script.
fn service(
    script: &str,
    remote_port: u16,
    local_port: u16,
    probe_seconds: u64,
) -> RemoteAgentService {
    RemoteAgentService::rejecting(
        RemoteConfig {
            mode: RemoteMode::Tunnel,
            url: "ws://127.0.0.1:1/sdk".to_string(),
            provider: "deepseek".to_string(),
            model: "deepseek-chat".to_string(),
            request_timeout_seconds: 10,
            tunnel_ssh: script.to_string(),
            tunnel_host: "build-box".to_string(),
            tunnel_remote_port: remote_port,
            tunnel_local_port: local_port,
            tunnel_probe_timeout_seconds: probe_seconds,
            ..RemoteConfig::default()
        },
        CancellationToken::default(),
    )
}

/// A forward that records what it was run with: the destination is the
/// configuration's, the port is the one the forward was given.
#[tokio::test]
async fn the_forward_is_run_with_the_configured_destination() {
    let ssh = script("arguments");
    let client = service(&ssh, 8765, 9_100, 1);

    let _ = client.connect().await;
    // The log is shared by every test in this binary, so the assertion is on
    // the last forward started rather than on the only one.
    let lines = starts("arguments").await;
    let arguments = lines
        .last()
        .unwrap_or_else(|| panic!("no forward: {lines:?}"));
    for expected in [
        "-N",
        "-L",
        // The destination is read on the far side, so it is the peer's own
        // loopback rather than the machine ssh logs into: `build-box` does not
        // resolve there.
        "127.0.0.1:9100:127.0.0.1:8765",
        "BatchMode=yes",
        "ExitOnForwardFailure=yes",
        "build-box",
    ] {
        assert!(arguments.contains(expected), "{arguments}");
    }
}

/// A peer reachable from `build-box` but not from here: the destination is
/// the configuration's, and it is still read on the far side.
#[tokio::test]
async fn a_named_destination_is_what_the_forward_lands_on() {
    let ssh = script("destination");
    let client = RemoteAgentService::rejecting(
        RemoteConfig {
            mode: RemoteMode::Tunnel,
            url: "ws://127.0.0.1:1/sdk".to_string(),
            provider: "deepseek".to_string(),
            model: "deepseek-chat".to_string(),
            request_timeout_seconds: 10,
            tunnel_ssh: ssh.to_string(),
            tunnel_host: "build-box".to_string(),
            tunnel_destination: Some("10.0.0.7".to_string()),
            tunnel_remote_port: 8765,
            tunnel_local_port: 9_100,
            tunnel_probe_timeout_seconds: 1,
            ..RemoteConfig::default()
        },
        CancellationToken::default(),
    );

    let _ = client.connect().await;
    let lines = starts("destination").await;
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(
        lines[0].contains("127.0.0.1:9100:10.0.0.7:8765"),
        "{}",
        lines[0]
    );
}

/// `tunnel:default` names no path: ssh resolves the name on the far side,
/// and the forward lands on the socket that came back.
#[tokio::test]
async fn a_name_is_resolved_on_the_far_side_and_the_forward_lands_on_that_socket() {
    let ssh = script("resolve");
    let client = RemoteAgentService::rejecting(
        RemoteConfig {
            mode: RemoteMode::Tunnel,
            url: "default".to_string(),
            provider: "deepseek".to_string(),
            model: "deepseek-chat".to_string(),
            request_timeout_seconds: 10,
            tunnel_ssh: ssh.to_string(),
            tunnel_host: "variante_server".to_string(),
            tunnel_remote_port: 0,
            tunnel_local_port: 9_110,
            tunnel_probe_timeout_seconds: 1,
            ..RemoteConfig::default()
        },
        CancellationToken::default(),
    );

    let _ = client.connect().await;
    let lines = starts("resolve").await;
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert!(
        lines[0].contains("127.0.0.1:9110:/tmp/fake-daemon.sock"),
        "{}",
        lines[0]
    );
    assert!(lines[0].contains("variante_server"), "{}", lines[0]);
}

/// A resolve command that prints nothing usable fails the connect with what
/// came back, rather than forwarding to an empty path.
#[tokio::test]
async fn a_resolve_that_prints_no_path_is_an_error() {
    let ssh = script("exec-last");
    let client = RemoteAgentService::rejecting(
        RemoteConfig {
            mode: RemoteMode::Tunnel,
            url: "default".to_string(),
            provider: "deepseek".to_string(),
            model: "deepseek-chat".to_string(),
            request_timeout_seconds: 10,
            tunnel_ssh: ssh.to_string(),
            tunnel_host: "variante_server".to_string(),
            tunnel_remote_port: 0,
            tunnel_local_port: 9_111,
            tunnel_probe_timeout_seconds: 1,
            tunnel_resolve_command: "/usr/bin/true".to_string(),
            ..RemoteConfig::default()
        },
        CancellationToken::default(),
    );

    let error = client
        .connect()
        .await
        .expect_err("the resolve printed no path");
    assert!(error.contains("printed no socket path"), "{error}");
}

/// A tunnel with no configured port has one picked, and dials that one.
#[tokio::test]
async fn a_tunnel_without_a_local_port_has_one_picked() {
    let ssh = script("picked-port");
    let client = service(&ssh, 8765, 0, 1);

    // What this asserts is that a port was picked and dialled; whether the
    // probe then finds nothing is `a_forward_that_never_accepts_a_connection`,
    // which fixes its port. A picked port is free when the kernel offers it
    // and may be taken before ssh binds it — the window a real `ssh -L` has
    // too — so the connect's outcome is not this test's subject.
    let outcome = client.connect().await;
    let lines = starts("picked-port").await;
    assert_eq!(lines.len(), 1, "{lines:?}");
    let local_port = lines[0]
        .split("127.0.0.1:")
        .nth(1)
        .and_then(|rest| rest.split(':').next())
        .and_then(|port| port.parse::<u16>().ok())
        .expect("the forward names a loopback port");
    assert_ne!(local_port, 0);
    if let Err(error) = outcome {
        // The failure names the port it gave up on, whichever way it ended.
        assert!(
            error.contains(&format!("127.0.0.1:{local_port}")),
            "{error}"
        );
        let state = client.tunnel_state().expect("the mode has a tunnel");
        if state.phase == TunnelPhase::Active {
            assert_eq!(state.local_port, Some(local_port));
        } else {
            assert_eq!(state.phase, TunnelPhase::Failed, "{error}");
        }
    }
}

/// A forward that never accepts a connection is an error naming the port,
/// and the state says why.
#[tokio::test]
async fn a_forward_that_never_accepts_a_connection_fails_the_connect() {
    let ssh = script("never-listens");
    let client = service(&ssh, 8765, 9_101, 1);

    let error = client.connect().await.expect_err("nothing listens there");
    assert!(error.contains("127.0.0.1:9101"), "{error}");
    assert!(error.contains("did not accept a connection"), "{error}");
    let state = client.tunnel_state().expect("the mode has a tunnel");
    assert_eq!(state.phase, TunnelPhase::Failed);
    assert!(state.failure.is_some());
    assert!(state.local_port.is_none());
}

/// A forward that exits at once fails the connect with ssh's own exit, rather
/// than waiting the probe out.
#[tokio::test]
async fn a_forward_that_exits_at_once_fails_the_connect_with_its_exit() {
    let ssh = script("exits-at-once");
    let client = service(&ssh, 8765, 9_102, 5);

    let error = client.connect().await.expect_err("ssh exited");
    assert!(error.contains("exited"), "{error}");
}

/// A forward that is not there at all is an error, not a panic.
#[tokio::test]
async fn a_forward_whose_program_is_missing_is_an_error() {
    let client = service("/nonexistent/ssh-binary", 8765, 9_103, 1);

    let error = client
        .connect()
        .await
        .expect_err("there is no such program");
    assert!(error.contains("was not started"), "{error}");
    assert_eq!(
        client.tunnel_state().expect("the mode has a tunnel").phase,
        TunnelPhase::Failed
    );
}

/// A mode of `tunnel` with no destination starts no ssh: the error says what
/// is missing.
#[tokio::test]
async fn a_tunnel_without_a_host_names_what_is_missing() {
    let client = RemoteAgentService::rejecting(
        RemoteConfig {
            mode: RemoteMode::Tunnel,
            url: "ws://127.0.0.1:1/sdk".to_string(),
            ..RemoteConfig::default()
        },
        CancellationToken::default(),
    );

    let error = client.connect().await.expect_err("no destination");
    assert!(error.contains("no tunnelHost"), "{error}");
    assert!(
        client.tunnel_state().is_none(),
        "a refused configuration starts nothing to report on"
    );
}

/// The endpoint a tunnel dials is its loopback port with the configured url's
/// path, so the peer's routing is the same as in `direct`.
#[tokio::test]
async fn a_tunnel_dials_the_loopback_port_with_the_configured_path() {
    let ssh = script("path");
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("a loopback port");
    let port = listener.local_addr().expect("the bound address").port();
    // The port accepts and closes, so the tunnel comes up but the WebSocket
    // handshake fails at once instead of waiting for a peer that never speaks.
    tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            drop(stream);
        }
    });
    let client = service(&ssh, 8765, port, 1);

    // Nothing speaks a WebSocket on that port, so the connect fails after the
    // tunnel came up: the message names the loopback endpoint and its path.
    let error = client.connect().await.expect_err("no WebSocket is served");
    assert!(
        error.contains(&format!("ws://127.0.0.1:{port}/sdk")),
        "{error}"
    );
    assert_eq!(
        client.tunnel_state().and_then(|state| state.local_port),
        Some(port)
    );
}

/// A connection is carried through the forward: the peer is served on the
/// port the tunnel is told to listen on, and the WebSocket reaches it.
#[tokio::test]
async fn a_peer_behind_a_forward_is_reached_through_it() {
    let (port, _peer) = peer().await;
    let ssh = script("end-to-end");
    let client = service(&ssh, 8765, port, 5);

    let connection = client.connect().await.expect("the peer is reached");
    assert_eq!(connection.server.name, "hanafubuki-agent");
    assert!(connection
        .url
        .starts_with(&format!("ws://127.0.0.1:{port}")));
    assert_eq!(
        client.tunnel_state().and_then(|state| state.local_port),
        Some(port)
    );
    assert!(client.server().is_some());
}

/// An idle tunnel is stopped: the forward does not outlive the connection
/// that needed it by more than the configured idle time.
///
/// The wait is a deadline rather than a count of sleeps: the sweeper runs on
/// its own interval, so how many polls it takes is a property of how loaded
/// the machine is, not of whether the tunnel stops. A fixed number of sleeps
/// failed under a full parallel run for that reason alone.
#[tokio::test]
async fn an_idle_tunnel_is_stopped() {
    let (port, _peer) = peer().await;
    let ssh = script("idle");
    let client = forwarding(ssh, port, 1);
    client.connect().await.expect("the peer is reached");
    assert_eq!(
        client.tunnel_state().map(|state| state.phase),
        Some(TunnelPhase::Active)
    );

    client.disconnect();
    // One second of idle plus at most one sweep interval, with room for a
    // runner that is busy with other suites.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    loop {
        if client.tunnel_state().map(|state| state.phase) == Some(TunnelPhase::Inactive) {
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "the idle tunnel was not stopped within 30s: {:?}",
            client.tunnel_state()
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Stopping the service stops the forward.
#[tokio::test]
async fn stopping_the_service_stops_its_forward() {
    let (port, _peer) = peer().await;
    let ssh = script("stop");
    let client = forwarding(ssh, port, 0);
    client.connect().await.expect("the peer is reached");

    client.stop();
    assert!(client.tunnel_state().is_none());
    assert!(client.connected().is_none());
}

/// A service whose forward is the script, listening on the peer's port, kept
/// for `idle_seconds` after its last use.
fn forwarding(ssh: String, port: u16, idle_seconds: u64) -> RemoteAgentService {
    RemoteAgentService::rejecting(
        RemoteConfig {
            mode: RemoteMode::Tunnel,
            url: format!("ws://127.0.0.1:{port}/sdk"),
            provider: "deepseek".to_string(),
            model: "deepseek-chat".to_string(),
            request_timeout_seconds: 10,
            tunnel_ssh: ssh,
            tunnel_host: "build-box".to_string(),
            tunnel_remote_port: 8765,
            tunnel_local_port: port,
            tunnel_probe_timeout_seconds: 5,
            tunnel_idle_stop_seconds: idle_seconds,
            ..RemoteConfig::default()
        },
        CancellationToken::default(),
    )
}
