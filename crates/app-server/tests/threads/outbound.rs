use super::*;
use hanafubuki_agent::test_support::{assistant_events, tool_events, FakeServer};
use hanafubuki_agent::{ApprovalUserDecision, ThreadNode};

#[tokio::test(flavor = "multi_thread")]
async fn model_routes_an_approved_operation_to_the_paired_runtime_only() {
    let host = Receiver::start("thread-receiver-model", None).await;
    let reply = |name, args| (tool_events(name, args), Duration::ZERO);
    let answer = || (assistant_events("Done."), Duration::ZERO);
    let model = FakeServer::start(vec![
        reply("list_threads", "{}"),
        reply(
            "send_message_to_thread",
            r#"{"threadId":1,"prompt":"do not route"}"#,
        ),
        reply(
            "send_message_to_thread",
            r#"{"peer":"studio","threadId":1,"prompt":"inspect workspace"}"#,
        ),
        answer(),
        reply(
            "wait_threads",
            r#"{"threads":[{"peer":"studio","threadId":1}],"timeoutMs":0}"#,
        ),
        answer(),
    ])
    .await;
    let paths = test_paths("thread-sender-model");
    let config = AgentConfig::new(&paths.config_dir);
    configure_test_provider(&config, &model.base_url, None);
    config
        .update_thread_directory(0, |directory| {
            directory.nodes.push(ThreadNode {
                name: "guest".into(),
                node_id: "b".repeat(32),
                enabled: true,
                ..Default::default()
            });
            Ok(())
        })
        .unwrap();
    let caller = reopen_service(config, test_host(&paths), &paths);
    caller.start_plugins().await;
    assert!(ThreadServer::start(caller.clone(), Some("guest"))
        .await
        .unwrap()
        .is_none());
    let socket = host.service.thread_listeners().socket.unwrap().unwrap();
    action(&caller,"threadPeers","add",None,1,json!({
        "name":"studio","localNode":"b".repeat(32),"nodeId":host.node,"enabled":true,"allowOutgoing":true,
        "outgoing.send":true,"outgoing.wait":true,"outgoing.list":true,"socketPath":socket,"connection.token":host.credential
    })).await;
    let test = serde_json::from_value(json!({
        "collection":"threadPeers", "record":"studio", "action":"test","expectedRevision":2, "values":{}
    })).unwrap();
    let result = caller.run_settings_action(test).await;
    #[cfg(windows)]
    if let Err(error) = hanafubuki_agent_local_socket::ensure_daemon_launcher() {
        assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
        assert!(result.err().unwrap().contains("non-elevated"));
        assert!(model.requests().is_empty());
        shutdown_service(caller).await;
        let _ = std::fs::remove_dir_all(paths.app_data_dir);
        host.close().await;
        return;
    }
    let probe = result.unwrap().message.unwrap();
    assert!(probe.contains(&host.node) && probe.contains("send"));
    caller
        .set_plugin_options(
            "threads".into(),
            serde_json::Map::from_iter([("peerTools".into(), json!(true))]),
        )
        .await
        .unwrap();
    let source = caller
        .create_session(AgentSessionMode::Default, None)
        .await
        .unwrap()
        .id;
    assert_eq!(source.value(), 1);
    let task = tokio::spawn({
        let caller = caller.clone();
        async move {
            caller
                .start_turn(source, "Please delegate only to studio".into())
                .await
        }
    });
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            if let Some(turn) = caller.snapshot(source).unwrap().turn {
                if let Some(request) = caller
                    .pending_approvals(source, turn.id, turn.generation)
                    .pop()
                {
                    assert!(
                        request.action.summary.contains("studio")
                            && request.action.summary.contains(&host.node)
                    );
                    assert!(request.action.summary.contains("inspect workspace"));
                    caller
                        .resolve_approval(
                            source,
                            turn.id,
                            turn.generation,
                            request.request_id,
                            ApprovalUserDecision::AllowOnce,
                        )
                        .unwrap();
                    break;
                }
            }
            assert!(!task.is_finished(), "expected a remote write approval");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(task.await.unwrap().unwrap().final_answer, "Done.");
    let output = |n: usize| {
        let request: Value = serde_json::from_slice(&model.requests()[n].body).unwrap();
        let value = &request["input"]
            .as_array()
            .unwrap()
            .iter()
            .rev()
            .find(|entry| entry["type"] == "function_call_output")
            .unwrap()["output"];
        value.as_str().map_or_else(
            || value.clone(),
            |text| serde_json::from_str(text).unwrap_or_else(|_| value.clone()),
        )
    };
    assert_eq!(output(1)["peers"][0]["peer"], "studio");
    assert!(output(1).get("threads").is_none());
    assert!(output(2).to_string().contains("disabled"));
    let receipt = output(3);
    assert_eq!(receipt["nodeId"], host.node, "{receipt}");
    assert_eq!(receipt["peer"], "studio");
    assert_eq!(receipt["threadId"], 1);
    assert_eq!(receipt["receipt"]["delivery"], "queued");
    assert!(receipt["receipt"]["operationId"].is_string());
    caller
        .start_turn(source, "Check status.".into())
        .await
        .unwrap();
    assert_eq!(output(5)["threads"][0]["state"], "plan");
    for request in model.requests() {
        let wire = String::from_utf8(request.body).unwrap();
        assert!(!wire.contains(&host.credential) && !wire.contains(&socket));
    }
    use hanafubuki_agent_app_server_protocol::threads::{
        ThreadProgressParams, ThreadReference, ThreadSearchParams,
    };
    let candidate = caller
        .search_peer_threads(ThreadSearchParams {
            source_thread_id: source.value(),
            peer: "studio".into(),
            search: String::new(),
        })
        .await
        .unwrap();
    assert_eq!(candidate.threads.len(), 1);
    assert_eq!(
        candidate.threads[0].address.node_id.as_ref(),
        Some(&host.node)
    );
    let check = ThreadProgressParams {
        source_thread_id: source.value(),
        target: ThreadReference {
            node_id: Some(host.node.clone()),
            thread_id: 1,
        },
        operation_id: Some(
            receipt["receipt"]["operationId"]
                .as_str()
                .unwrap()
                .to_string(),
        ),
    };
    let progress = caller.inspect_thread(check.clone()).await.unwrap();
    assert_eq!(
        progress.receipt.unwrap().delivery,
        hanafubuki_agent_app_server_protocol::threads::Delivery::Queued
    );
    assert!(progress.answer.is_none());
    action(
        &caller,
        "threadPeers",
        "save",
        Some("studio"),
        2,
        json!({"name":"moved"}),
    )
    .await;
    let renamed = caller.inspect_thread(check.clone()).await.unwrap();
    assert_eq!(renamed.address.peer.as_deref(), Some("moved"));
    action(
        &caller,
        "threadPeers",
        "save",
        Some("moved"),
        3,
        json!({"name":"studio","nodeId":"c".repeat(32)}),
    )
    .await;
    assert!(caller.inspect_thread(check).await.is_err());
    shutdown_service(caller).await;
    let _ = std::fs::remove_dir_all(paths.app_data_dir);
    host.close().await;
}
