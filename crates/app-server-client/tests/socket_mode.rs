//! The `socket` mode: a peer on this machine, reached at its control socket
//! rather than a port. Nothing authenticates beyond being able to open the
//! path, which is what the directory's mode bounds.

use std::time::Duration;

use hanafubuki_agent_app_server_client::{RemoteAgentService, RemoteConfig, RemoteMode};
use hanafubuki_agent_app_server_protocol::error::PROTOCOL_VERSION;
use hanafubuki_agent_app_server_protocol::frame::{Frame, LineDecoder};
use hanafubuki_agent_foundation::cancellation::CancellationToken;
use hanafubuki_agent_local_socket::UnixListener;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

/// A peer that answers `initialize` over a socket and nothing else.
async fn serve_initialize(
    path: std::path::PathBuf,
    node: Option<&'static str>,
) -> tokio::task::JoinHandle<()> {
    if let Some(directory) = path.parent() {
        hanafubuki_agent_local_socket::prepare_private_socket_directory(directory)
            .await
            .expect("a private directory");
    }
    let mut listener = UnixListener::bind(&path).await.expect("the socket binds");
    tokio::spawn(async move {
        let mut stream = listener.accept().await.expect("a connection");
        let mut decoder = LineDecoder::new();
        let mut buffer = vec![0u8; 64 * 1024];
        loop {
            let read = stream.read(&mut buffer).await.expect("a read");
            if read == 0 {
                return;
            }
            for frame in decoder.push(&buffer[..read]).0 {
                let Frame::Request { id, method, .. } = frame else {
                    continue;
                };
                if method != "initialize" {
                    continue;
                }
                let answer = Frame::response(
                    id,
                    serde_json::json!({
                        "serverInfo": { "name": "hanafubuki-agent", "version": "0.17.0" },
                        "threads":node.map(|node_id|serde_json::json!({
                            "nodeId":node_id,"instanceId":"fresh",
                            "version":hanafubuki_agent_app_server_protocol::threads::THREAD_PROTOCOL_VERSION,
                            "permissions":{"send":true}
                        })),
                        "protocolVersion": PROTOCOL_VERSION,
                    }),
                );
                let line = answer.to_line().expect("a line");
                stream.write_all(line.as_bytes()).await.expect("a write");
            }
        }
    })
}

fn config(path: &std::path::Path) -> RemoteConfig {
    RemoteConfig {
        mode: RemoteMode::Socket,
        url: path.to_string_lossy().to_string(),
        provider: "provider".to_string(),
        model: "model".to_string(),
        request_timeout_seconds: 10,
        ..RemoteConfig::default()
    }
}

#[tokio::test]
async fn a_socket_peer_is_reached_without_a_token() {
    let directory =
        std::env::temp_dir().join(format!("hanafubuki-socket-mode-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&directory);
    let path = directory.join("app-server.sock");
    let serving = serve_initialize(path.clone(), None).await;
    // The listener is bound before the client dials: `serve_initialize`
    // awaits the bind, and only the accept is in the task.
    tokio::time::sleep(Duration::from_millis(50)).await;

    let client = RemoteAgentService::rejecting(config(&path), CancellationToken::default());
    let connection = client.connect().await.expect("the socket peer is reached");
    assert_eq!(connection.server.name, "hanafubuki-agent");

    serving.abort();
    let _ = std::fs::remove_dir_all(&directory);
}

/// A path nothing listens on is an error, not a hang.
#[tokio::test]
async fn a_path_nothing_listens_on_is_refused() {
    let directory =
        std::env::temp_dir().join(format!("hanafubuki-socket-absent-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&directory);
    let path = directory.join("nothing.sock");
    let client = RemoteAgentService::rejecting(config(&path), CancellationToken::default());
    let error = client.connect().await.expect_err("nothing listens there");
    assert!(error.contains("was not reached"), "{error}");
}

#[tokio::test]
async fn a_thread_client_requires_a_key_and_its_paired_node_even_on_a_private_socket() {
    use hanafubuki_agent_app_server_client::ThreadClient;
    let directory = std::env::temp_dir().join(format!("hf-thread-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&directory);
    assert!(ThreadClient::new(config(&directory.join("private")), "paired".into()).is_err());
    for (index, node) in [None, Some("other"), Some("paired")]
        .into_iter()
        .enumerate()
    {
        let path = directory.join(format!("{index}.sock"));
        let serving = serve_initialize(path.clone(), node).await;
        let settings = RemoteConfig {
            token: Some("fixture".into()),
            ..config(&path)
        };
        let client = ThreadClient::new(settings, "paired".into()).unwrap();
        let result = client.connect().await;
        #[cfg(windows)]
        if let Err(error) = hanafubuki_agent_local_socket::ensure_daemon_launcher() {
            assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
            assert!(result.err().unwrap().contains("non-elevated"));
            serving.abort();
            continue;
        }
        match result {
            Ok(connection) => {
                assert_eq!(node, Some("paired"));
                assert!(connection.identity.permissions.send);
                assert!(!connection.identity.permissions.read);
            }
            Err(message) => {
                assert_ne!(node, Some("paired"), "{message}");
                assert!(
                    message.contains(if node.is_none() {
                        "does not support"
                    } else {
                        "another thread node"
                    }),
                    "{message}"
                );
            }
        }
        serving.abort();
    }
    let _ = std::fs::remove_dir_all(&directory);
}
