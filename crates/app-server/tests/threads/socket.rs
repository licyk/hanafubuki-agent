use super::*;

// Windows CI runs elevated. A private socket must refuse this process
// before it supplies the pairing key, even if it owns the listener.
async fn connect(
    client: &ThreadClient,
) -> Option<hanafubuki_agent_app_server_client::ThreadConnection> {
    let result = client.connect().await;
    #[cfg(windows)]
    if let Err(error) = hanafubuki_agent_local_socket::ensure_daemon_launcher() {
        assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
        assert!(result.err().unwrap().contains("non-elevated"));
        return None;
    }
    Some(result.unwrap())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_private_listener_shares_only_selected_sessions_and_releases_its_binding() {
    let host = Receiver::start("thread-private", None).await;
    let client = host.client();
    if let Some(connection) = connect(&client).await {
        let identity = connection.identity.clone();
        assert_eq!(identity.node_id, host.node);
        assert!(identity.permissions.send && !identity.permissions.read);
        let ThreadReply::List(page) = connection.call(list()).await.unwrap() else {
            panic!()
        };
        assert_eq!(page.threads.len(), 1);
        assert_eq!(page.threads[0].address.thread_id, 1);
        assert!(client
            .connect()
            .await
            .unwrap()
            .call(ThreadCall {
                source_thread_id: 1,
                request: ThreadRequest::Read(ThreadReadQuery {
                    thread_id: 1,
                    page_size: 1,
                    cursor: None,
                    through_revision: None
                })
            })
            .await
            .is_err());
    }
    let path = host.temp.path().join("threads/peer.sock");
    let conflict = Receiver::start("thread-conflicting", Some(path.clone())).await;
    assert!(conflict.service.thread_listeners().socket.unwrap().is_err());
    assert!(conflict
        .service
        .thread_listeners()
        .websocket
        .unwrap()
        .is_ok());
    conflict.close().await;
    let held = connect(&client).await;
    if let Some(connection) = &held {
        assert_eq!(connection.identity.node_id, host.node);
    }
    host.close().await;
    assert!(client.connect().await.is_err());
    assert!(!path.exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn plugin_disable_and_reenable_release_and_rebind_the_selected_endpoints() {
    let host = Receiver::start("thread-toggle", None).await;
    let client = host.client();
    let before = connect(&client).await.map(|connection| connection.identity);
    for enabled in [false, true] {
        host.service
            .set_plugin_enabled("threads".into(), enabled)
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(15), async {
            loop {
                if host.service.thread_listeners().socket.is_some() == enabled {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
        if enabled {
            assert_eq!(
                connect(&client).await.map(|connection| connection.identity),
                before
            );
        } else {
            assert!(client.connect().await.is_err());
        }
    }
    host.close().await;
}
