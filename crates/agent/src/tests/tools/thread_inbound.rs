use super::*;
use hanafubuki_agent_app_server_protocol::threads::{
    Delivery, ThreadCall, ThreadChange, ThreadCommit, ThreadReply, ThreadRequest, ThreadState,
};
use hanafubuki_agent_config::thread_peers::{ThreadNode, ThreadPeer, ThreadRights};

async fn call(
    service: &AgentApplicationService,
    grant: &ThreadGrant,
    request: ThreadRequest,
) -> Result<ThreadReply, String> {
    service
        .handle_thread_call(
            grant,
            request.method(),
            ThreadCall {
                source_thread_id: 1,
                request,
            },
            AgentCancellationToken::default(),
        )
        .await
}

#[tokio::test(flavor = "multi_thread")]
async fn inbound_grants_hide_metadata_and_bind_each_message_to_the_receiving_runtime() {
    let server = FakeServer::start(vec![]).await;
    let (service, paths, config) = service_with_config("thread-receiver", |_, config| {
        configure_test_provider(config, &server.base_url, None)
    });
    let target = service
        .create_session(AgentSessionMode::Plan, None)
        .await
        .unwrap()
        .id;
    assert_eq!(target.value(), 1);
    let other = service
        .create_session(AgentSessionMode::Plan, None)
        .await
        .unwrap()
        .id;
    let local = "a".repeat(32);
    let remote = "b".repeat(32);
    config
        .update_thread_directory(0, |dir| {
            dir.nodes.push(ThreadNode {
                node_id: local.clone(),
                name: "desk".into(),
                enabled: true,
                socket_enabled: true,
                socket_path: config.thread_socket_path(&local),
                ..Default::default()
            });
            dir.peers.push(ThreadPeer {
                name: "laptop".into(),
                node_id: remote.clone(),
                local_node: local.clone(),
                enabled: true,
                allow_incoming: true,
                token_digest: Some("c".repeat(64)),
                shared_threads: vec!["1".into()],
                incoming: ThreadRights {
                    send: true,
                    ..Default::default()
                },
                ..Default::default()
            });
            Ok(())
        })
        .unwrap();
    assert!(service.select_thread_node(Some("missing")).await.is_err());
    assert_eq!(
        service
            .select_thread_node(Some("desk"))
            .await
            .unwrap()
            .unwrap()
            .node_id,
        local
    );
    assert!(config.thread_directory().unwrap().active_node_id.is_none());
    assert!(service
        .thread_grants(ThreadTransport::WebSocket)
        .await
        .is_err());
    let grant = service
        .thread_grants(ThreadTransport::Socket)
        .await
        .unwrap()
        .pop()
        .unwrap();
    let send = |thread_id, body: &str, commit| ThreadRequest::Change {
        change: ThreadChange::Send {
            thread_id,
            prompt: body.into(),
        },
        commit,
    };
    assert!(
        call(&service, &grant, ThreadRequest::List(Default::default()))
            .await
            .is_err()
    );
    let unavailable = call(&service, &grant, send(other.value(), "test", None))
        .await
        .unwrap_err();
    assert_eq!(
        unavailable,
        call(&service, &grant, send(999, "test", None))
            .await
            .unwrap_err()
    );
    let ThreadReply::Preview(preview) =
        call(&service, &grant, send(1, "work", None)).await.unwrap()
    else {
        panic!()
    };
    assert!(preview.title.is_none() && preview.workspaces.is_empty());
    let commit = ThreadCommit {
        stamp: preview.stamp,
        operation_id: "once".into(),
        turn_id: 1,
        call_id: "tool".into(),
    };
    assert!(
        call(&service, &grant, send(1, "changed", Some(commit.clone())))
            .await
            .is_err()
    );
    for _ in 0..2 {
        let ThreadReply::Changed(view) =
            call(&service, &grant, send(1, "work", Some(commit.clone())))
                .await
                .unwrap()
        else {
            panic!()
        };
        assert_eq!(view.state, ThreadState::Unknown);
        assert!(
            view.workspace.is_none()
                && view.title.is_none()
                && view.cursor.is_empty()
                && view.updated_at.is_none()
        );
        assert_eq!(view.receipt.unwrap().delivery, Delivery::Queued);
    }
    let message = ThreadRequest::Receipt {
        thread_id: 1,
        operation_id: "once".into(),
    };
    let ThreadReply::Receipt(Some(receipt)) =
        call(&service, &grant, message.clone()).await.unwrap()
    else {
        panic!()
    };
    assert_eq!(receipt.delivery, Delivery::Queued);
    assert_eq!(receipt.turn_id, None);
    let observation = service.core.observe_thread(target, None).unwrap();
    assert_eq!(observation.last_wake_sequence, 1);
    config
        .update_thread_directory(1, |dir| {
            dir.peers[0].token_digest = None;
            Ok(())
        })
        .unwrap();
    assert!(service.thread_handshake(&grant).await.is_err());
    assert!(call(&service, &grant, message).await.is_err());
    assert_eq!(
        service.shutdown(Instant::now() + TEST_SHUTDOWN_DEADLINE),
        []
    );
    let _ = std::fs::remove_dir_all(paths.app_data_dir);
}
