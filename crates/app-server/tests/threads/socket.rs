use super::*;

#[tokio::test(flavor = "multi_thread")]
async fn a_private_listener_shares_only_selected_sessions_and_releases_its_binding() {
    let host = Receiver::start("thread-private", None).await;
    let client = host.client();
    let connection = client.connect().await.unwrap();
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
    let path = host.temp.path().join("threads/peer.sock");
    let conflict = Receiver::start("thread-conflicting", Some(path.clone())).await;
    assert!(conflict.service.thread_listeners().socket.unwrap().is_err());
    assert!(conflict
        .service
        .thread_listeners()
        .websocket
        .unwrap()
        .is_ok());
    assert_eq!(client.connect().await.unwrap().identity, identity);
    conflict.close().await;
    let _held = client.connect().await.unwrap();
    host.close().await;
    assert!(client.connect().await.is_err());
    assert!(!path.exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn plugin_disable_and_reenable_release_and_rebind_the_selected_endpoints() {
    let host = Receiver::start("thread-toggle", None).await;
    let client = host.client();
    let before = client.connect().await.unwrap().identity;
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
            assert_eq!(client.connect().await.unwrap().identity, before);
        } else {
            assert!(client.connect().await.is_err());
        }
    }
    host.close().await;
}
