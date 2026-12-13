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
    let legacy: hanafubuki_agent_app_server_protocol::InitializeResult =
        serde_json::from_value(answer["result"].clone()).unwrap();
    assert!(!legacy.trajectory);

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

#[tokio::test(flavor = "multi_thread")]
async fn the_socket_advertises_trajectory_and_reports_plugin_availability_separately() {
    use hanafubuki_agent::{
        test_support::{configure_test_provider, service_with_host, shutdown_service, test_host},
        trajectory::{TrajectoryPage, TrajectoryPageRequest},
        AgentCancellationToken, AgentSessionId, RemoteAgentService, RemoteConfig, RemoteMode,
    };
    use hanafubuki_agent_app_server::{AppServer, AppServerOptions};
    use hanafubuki_agent_app_server_protocol::{
        method::METHOD_SESSION_TRAJECTORY_PAGE, ServerInfo,
    };
    use std::sync::Arc;
    let (service, _paths, _config) =
        service_with_host("trajectory-socket", test_host, |_, config| {
            configure_test_provider(config, "http://127.0.0.1:1", None);
            config.set_plugin_disabled("trajectory", true).unwrap();
        });
    service.start_plugins().await;
    let agent = Arc::new(service.clone());
    let root = tempfile::tempdir().unwrap();
    // The listener sets the Windows DACL when it creates the socket directory.
    let socket = root.path().join("s").join("agent.sock");
    let listening = listen(socket.clone(), move |carrier| {
        let agent = agent.clone();
        async move {
            AppServer::new(
                agent,
                AppServerOptions {
                    server: ServerInfo {
                        name: "agent".into(),
                        version: "test".into(),
                    },
                },
            )
            .serve(carrier)
            .await
        }
    })
    .await
    .unwrap();
    let client = RemoteAgentService::rejecting(
        RemoteConfig {
            mode: RemoteMode::Socket,
            url: socket.to_string_lossy().into(),
            ..Default::default()
        },
        AgentCancellationToken::default(),
    );
    let info = client.connect().await.unwrap().server;
    assert!(info.trajectory && !info.trajectory_enabled);
    let mut changes = client.subscribe().unwrap();
    let id = client.create_session(None, None).await.unwrap();
    let query = TrajectoryPageRequest::latest(AgentSessionId::new(id), 1);
    let disabled: Option<TrajectoryPage> = client
        .request_feature(METHOD_SESSION_TRAJECTORY_PAGE, &query)
        .await
        .unwrap();
    assert!(disabled.is_none());
    for enabled in [true, false, true] {
        service
            .set_plugin_enabled("trajectory".into(), enabled)
            .await
            .unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(15), async {
            loop {
                if let hanafubuki_agent::RemoteEvent::TrajectoryChanged { enabled: actual } =
                    changes.recv().await.unwrap()
                {
                    assert_eq!(actual, enabled);
                    break;
                }
            }
        })
        .await
        .unwrap();
        assert_eq!(client.server().unwrap().trajectory_enabled, enabled);
        let page: Option<TrajectoryPage> = client
            .request_feature(METHOD_SESSION_TRAJECTORY_PAGE, &query)
            .await
            .unwrap();
        assert_eq!(page.is_some(), enabled);
    }
    client.disconnect();
    listening.stop();
    shutdown_service(service).await;
}
