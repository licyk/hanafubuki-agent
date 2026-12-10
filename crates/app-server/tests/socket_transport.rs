//! The socket carrier, over a real path: a listener binds it, a client
//! connects, one `initialize` is answered, and the path is this user's alone.
//!
//! The carrier is the same one `daemon start` serves, so this is the
//! "start, connect, one question, stop" walk that a host does — without the
//! process management, which `daemon`'s own commands cover.

use hanafubuki_agent_app_server::transport::socket::{instance_socket_path, listen};
use hanafubuki_agent_app_server_protocol::error::PROTOCOL_VERSION;
use hanafubuki_agent_app_server_protocol::frame::Frame;
use hanafubuki_agent_app_server_protocol::RequestId;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// Serves `initialize` and nothing else, so the test needs no Agent.
async fn serve_initialize(
    carrier: hanafubuki_agent_app_server::transport::Carrier,
) -> Result<(), String> {
    let hanafubuki_agent_app_server::transport::Carrier {
        mut inbound,
        outbound,
        running,
        ..
    } = carrier;
    let running = tokio::spawn(running);
    while let Some(frame) = inbound.recv().await {
        let Frame::Request { id, method, .. } = frame else {
            continue;
        };
        if method != "initialize" {
            continue;
        }
        let _ = outbound.send(Frame::response(
            id,
            serde_json::json!({
                "serverInfo": { "name": "hanafubuki-agent", "version": "test" },
                "protocolVersion": PROTOCOL_VERSION,
            }),
        ));
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    running.abort();
    Ok(())
}

#[tokio::test]
async fn a_host_reaches_the_server_over_a_socket_and_is_answered() {
    let directory = std::env::temp_dir().join(format!(
        "hanafubuki-socket-transport-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&directory);
    let path = directory.join("app-server.sock");
    let listening = listen(path.clone(), serve_initialize)
        .await
        .expect("the socket is bound");
    assert_eq!(listening.path, path);

    let mut stream = hanafubuki_agent_local_socket::UnixStream::connect(&path)
        .await
        .expect("the socket is reached");
    let request = Frame::request(
        RequestId::Number(1),
        "initialize",
        Some(serde_json::json!({ "cwd": "/work", "protocolVersion": PROTOCOL_VERSION })),
    );
    stream
        .write_all(request.to_line().expect("a line").as_bytes())
        .await
        .expect("the request is written");

    let mut buffer = vec![0u8; 4096];
    let read = tokio::time::timeout(std::time::Duration::from_secs(10), stream.read(&mut buffer))
        .await
        .expect("an answer arrives")
        .expect("the socket is readable");
    let answer: serde_json::Value =
        serde_json::from_slice(&buffer[..read]).expect("the answer is one frame");
    assert_eq!(answer["result"]["serverInfo"]["name"], "hanafubuki-agent");

    listening.stop();
    let _ = std::fs::remove_dir_all(&directory);
}

/// The rendezvous path is this user's alone: a socket another account could
/// open would be the credential the socket transport does not ask for.
#[cfg(unix)]
#[tokio::test]
async fn the_bound_socket_is_owner_only() {
    use std::os::unix::fs::PermissionsExt;

    let directory =
        std::env::temp_dir().join(format!("hanafubuki-socket-perms-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&directory);
    let path = directory.join("app-server.sock");
    let listening = listen(path.clone(), serve_initialize)
        .await
        .expect("the socket is bound");

    let mode = std::fs::metadata(&path)
        .expect("the socket exists")
        .permissions()
        .mode();
    assert_eq!(mode & 0o777, 0o600, "the socket is {mode:o}, not 0600");
    let directory_mode = std::fs::metadata(&directory)
        .expect("the directory exists")
        .permissions()
        .mode();
    assert_eq!(
        directory_mode & 0o777,
        0o700,
        "the directory is {directory_mode:o}, not 0700"
    );

    listening.stop();
    let _ = std::fs::remove_dir_all(&directory);
}

/// A daemon that is gone leaves a socket path behind; the next one binds over
/// it rather than failing on a file nobody is listening at.
#[tokio::test]
async fn a_stale_socket_path_is_rebound() {
    let directory =
        std::env::temp_dir().join(format!("hanafubuki-socket-stale-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&directory);
    let path = directory.join("app-server.sock");
    let first = listen(path.clone(), serve_initialize)
        .await
        .expect("the socket is bound");
    first.stop();
    // The path is still there and is a socket; binding again has to work.
    let second = listen(path.clone(), serve_initialize)
        .await
        .expect("a stale path is rebound");
    second.stop();
    let _ = std::fs::remove_dir_all(&directory);
}

/// The default path is under the runtime directory a session owns.
#[test]
fn the_default_path_is_a_named_socket_under_the_runtime_directory() {
    let path = instance_socket_path("aabbcc").unwrap();
    assert!(path.ends_with("aabbcc.sock"), "{}", path.display());
}

/// That default is nested inside a runtime directory a fresh login has not made
/// yet, so the directory has to be created by whatever also secures it: one
/// made first would only inherit its parent's, which is not this user's alone.
#[tokio::test]
async fn a_nested_socket_directory_is_made_private_with_its_ancestors() {
    // `sun_path` is 104 bytes on macOS and the temporary directory there is
    // long, so the root and what hangs under it keep short names.
    let root = std::env::temp_dir().join(format!("hbs{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let directory = root.join("ha");
    let path = directory.join("app-server.sock");
    let listening = listen(path.clone(), serve_initialize)
        .await
        .expect("the socket is bound");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&directory)
            .expect("the directory exists")
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o700, "the directory is {mode:o}, not 0700");
    }
    listening.stop();
    let _ = std::fs::remove_dir_all(&root);
}

#[tokio::test]
async fn another_listener_cannot_replace_the_live_rendezvous() {
    let dir = std::env::temp_dir().join(format!("hasock{}", std::process::id()));
    let path = dir.join("agent.sock");
    let first = listen(path.clone(), serve_initialize).await.unwrap();
    assert!(listen(path.clone(), serve_initialize).await.is_err());
    let mut stream = hanafubuki_agent_local_socket::UnixStream::connect(&path)
        .await
        .unwrap();
    stream
        .write_all(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{}}\n")
        .await
        .unwrap();
    let mut response = [0u8; 512];
    let n = stream.read(&mut response).await.unwrap();
    assert!(String::from_utf8_lossy(&response[..n]).contains("serverInfo"));
    drop(stream);
    first.stop();
    let _ = std::fs::remove_dir_all(dir);
}
