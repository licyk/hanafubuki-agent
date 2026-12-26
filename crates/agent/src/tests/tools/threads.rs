use super::*;
use serde_json::Value;

#[tokio::test]
async fn referenced_task_is_read_live_through_the_model_tool_pipeline() {
    let server = FakeServer::start(vec![
        (
            reasoning_assistant_events("Earlier task answer."),
            Duration::ZERO,
        ),
        (
            tool_events("read_thread", r#"{"threadId":1}"#),
            Duration::ZERO,
        ),
        (
            assistant_events("I read the referenced conversation."),
            Duration::ZERO,
        ),
    ])
    .await;
    let (service, paths) = configured_service("read-referenced-thread", &server.base_url);
    let referenced = service
        .create_session(AgentSessionMode::Default, None)
        .await
        .unwrap();
    assert_eq!(referenced.id.value(), 1);
    service
        .start_turn(referenced.id, "Earlier task request.".into())
        .await
        .unwrap();
    let current = service
        .create_session(AgentSessionMode::Default, None)
        .await
        .unwrap();
    let answer = service
        .start_turn(current.id, "Continue [@earlier task](thread://1)".into())
        .await
        .unwrap();
    assert_eq!(answer.final_answer, "I read the referenced conversation.");
    let request: Value = serde_json::from_slice(&server.requests()[2].body).unwrap();
    let output = request["input"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["type"] == "function_call_output")
        .unwrap()
        .to_string();
    assert!(output.contains("Earlier task request."), "{output}");
    assert!(output.contains("Earlier task answer."), "{output}");
    assert!(!output.contains("A summary that arrives whole."));
    assert!(!service
        .events_since(current.id, None)
        .unwrap()
        .events
        .iter()
        .any(|event| matches!(event.kind, AgentEventKind::ApprovalRequested { .. })));
    assert_eq!(
        service.shutdown(Instant::now() + TEST_SHUTDOWN_DEADLINE),
        []
    );
    let _ = std::fs::remove_dir_all(paths.app_data_dir);
}

async fn mode(service: &AgentApplicationService, value: &str) {
    let mut options = serde_json::Map::new();
    options.insert("localMode".into(), json!(value));
    service
        .set_plugin_options("threads".into(), options)
        .await
        .unwrap();
}

fn tool_output(server: &FakeServer, index: usize) -> Value {
    let request: Value = serde_json::from_slice(&server.requests()[index].body).unwrap();
    let output = &request["input"]
        .as_array()
        .unwrap()
        .iter()
        .rev()
        .find(|item| item["type"] == "function_call_output")
        .unwrap()["output"];
    match output.as_str() {
        Some(text) => serde_json::from_str(text).unwrap_or_else(|_| output.clone()),
        None => output.clone(),
    }
}

async fn approval(
    service: &AgentApplicationService,
    id: AgentSessionId,
) -> (AgentTurnId, AgentGeneration, ApprovalRequest) {
    tokio::time::timeout(TEST_WAIT, async {
        loop {
            let mut changes = service.core.subscribe_session_changes(id);
            if let Some(turn) = service.snapshot(id).unwrap().turn {
                if let Some(request) = service
                    .pending_approvals(id, turn.id, turn.generation)
                    .pop()
                {
                    return (turn.id, turn.generation, request);
                }
            }
            changes.changed().await.unwrap();
        }
    })
    .await
    .expect("thread approval")
}

async fn decide(
    service: &AgentApplicationService,
    id: AgentSessionId,
    decision: ApprovalUserDecision,
) -> String {
    let (turn, generation, request) = approval(service, id).await;
    assert_eq!(request.action.kind, ApprovalActionKind::ThreadOperation);
    assert!(request.offers_allow_for_session);
    service
        .resolve_approval(id, turn, generation, request.request_id, decision)
        .unwrap();
    request.action.summary
}

fn full_access(service: &AgentApplicationService, id: AgentSessionId) {
    service
        .set_session_permission_mode(id, AgentPermissionMode::FullAccess)
        .unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn thread_writes_follow_the_permission_mode_instead_of_asking_the_person() {
    let send = || {
        tool_events(
            "send_message_to_thread",
            r#"{"threadId":1,"prompt":"Hello."}"#,
        )
    };
    let server = FakeServer::start(vec![
        (assistant_events("Old answer"), Duration::ZERO),
        (send(), Duration::ZERO),
        (assistant_events("Sent."), Duration::ZERO),
    ])
    .await;
    let (service, paths) = configured_service("threads-permission-mode", &server.base_url);
    let target = service
        .create_session(AgentSessionMode::Default, None)
        .await
        .unwrap()
        .id;
    let source = service
        .create_session(AgentSessionMode::Default, None)
        .await
        .unwrap()
        .id;
    service
        .start_turn(target, "Initial request.".into())
        .await
        .unwrap();
    mode(&service, "collaborate").await;
    full_access(&service, source);
    service.start_turn(source, "Send it.".into()).await.unwrap();
    assert!(!service
        .events_since(source, None)
        .unwrap()
        .events
        .iter()
        .any(|event| matches!(event.kind, AgentEventKind::ApprovalRequested { .. })));
    assert_eq!(service.snapshot(target).unwrap().pending_wake_events, 1);
    assert_eq!(
        service.shutdown(Instant::now() + TEST_SHUTDOWN_DEADLINE),
        []
    );
    let _ = std::fs::remove_dir_all(paths.app_data_dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_manual_thread_write_still_asks_the_person_before_delivering() {
    let server = FakeServer::start(vec![
        (assistant_events("Old answer"), Duration::ZERO),
        (
            tool_events(
                "send_message_to_thread",
                r#"{"threadId":1,"prompt":"Hello."}"#,
            ),
            Duration::ZERO,
        ),
        (assistant_events("Sent."), Duration::ZERO),
    ])
    .await;
    let (service, paths) = configured_service("threads-manual-approval", &server.base_url);
    let target = service
        .create_session(AgentSessionMode::Default, None)
        .await
        .unwrap()
        .id;
    let source = service
        .create_session(AgentSessionMode::Default, None)
        .await
        .unwrap()
        .id;
    service
        .start_turn(target, "Initial request.".into())
        .await
        .unwrap();
    mode(&service, "collaborate").await;
    let sending = caller(&service, source);
    let summary = decide(&service, source, ApprovalUserDecision::AllowOnce).await;
    assert!(
        summary.contains("Hello.") && summary.contains("thread 1"),
        "{summary}"
    );
    sending.await.unwrap();
    assert_eq!(service.snapshot(target).unwrap().pending_wake_events, 1);
    assert_eq!(
        service.shutdown(Instant::now() + TEST_SHUTDOWN_DEADLINE),
        []
    );
    let _ = std::fs::remove_dir_all(paths.app_data_dir);
}

fn caller(
    service: &AgentApplicationService,
    id: AgentSessionId,
) -> tokio::task::JoinHandle<AgentTurnOutcome> {
    let service = service.clone();
    tokio::spawn(async move {
        service
            .start_turn(id, "Please delegate.".into())
            .await
            .unwrap()
    })
}

#[tokio::test(flavor = "multi_thread")]
async fn local_collaboration_preserves_authority_receipts_and_exact_turn_results() {
    let send = || {
        tool_events(
            "send_message_to_thread",
            r#"{"threadId":1,"prompt":"First line\nSecond <line>"}"#,
        )
    };
    let server = FakeServer::start(vec![
        (assistant_events("Old answer"), Duration::ZERO),
        (
            tool_events("list_threads", r#"{"pageSize":1}"#),
            Duration::ZERO,
        ),
        (assistant_events("Listed."), Duration::ZERO),
        (send(), Duration::ZERO),
        (assistant_events("Denied."), Duration::ZERO),
        (send(), Duration::ZERO),
        (assistant_events("Sent."), Duration::ZERO),
        (assistant_events("New answer."), Duration::ZERO),
        (
            tool_events("read_thread", r#"{"threadId":1}"#),
            Duration::ZERO,
        ),
        (assistant_events("Read."), Duration::ZERO),
    ])
    .await;
    let (service, paths) = configured_service("threads-collaborate", &server.base_url);
    let target = service
        .create_session(AgentSessionMode::Default, None)
        .await
        .unwrap()
        .id;
    let source = service
        .create_session(AgentSessionMode::Default, None)
        .await
        .unwrap()
        .id;
    service
        .start_turn(target, "Initial request.\ntoken=private_value".into())
        .await
        .unwrap();
    mode(&service, "collaborate").await;
    service
        .start_turn(source, "List threads.".into())
        .await
        .unwrap();
    let listed = tool_output(&server, 2);
    assert_eq!(listed["threads"][0]["threadId"], 1, "{listed}");
    assert!(listed["nextCursor"].is_null());
    let denied = caller(&service, source);
    let summary = decide(&service, source, ApprovalUserDecision::Deny).await;
    assert!(
        summary.contains("First line\nSecond <line>")
            && summary.contains("thread 2")
            && summary.contains("thread 1"),
        "{summary}"
    );
    denied.await.unwrap();
    assert_eq!(service.snapshot(target).unwrap().pending_wake_events, 0);
    let sent = caller(&service, source);
    decide(&service, source, ApprovalUserDecision::AllowOnce).await;
    sent.await.unwrap();
    assert_eq!(
        service.snapshot(target).unwrap().pending_wake_events,
        1,
        "{}",
        tool_output(&server, 6)
    );
    let result = tool_output(&server, 6);
    assert_eq!(result["receipt"]["delivery"], "queued", "{result}");
    let operation = result["receipt"]["operationId"].as_str().unwrap();
    let check = || {
        service
            .core
            .observe_thread(
                target,
                Some(hanafubuki_agent_kernel::AgentThreadOperation {
                    node_id: None,
                    thread_id: source,
                    operation_id: operation,
                }),
            )
            .unwrap()
            .receipt
            .unwrap()
    };
    assert_eq!(check().turn_id, None);
    let pending = service
        .thread_progress(source, target, Some(operation.into()))
        .await
        .unwrap();
    assert_eq!(
        result["cursor"], pending.cursor,
        "the first wait starts at the committed message"
    );
    assert!(
        pending.answer.is_none() && pending.outcome.is_none(),
        "{pending:?}"
    );
    let accepted = crate::tests::wake::run_wake_turn(&service, target).await;
    assert_eq!(check().turn_id, Some(accepted.turn_id));
    let done = service
        .thread_progress(source, target, Some(operation.into()))
        .await
        .unwrap();
    assert_eq!(done.answer.as_deref(), Some("New answer."), "{done:?}");
    let received = String::from_utf8(server.requests()[7].body.clone()).unwrap();
    assert_eq!(received.matches("Message from Agent thread 2").count(), 1);
    assert!(received.contains("Second &lt;line&gt;"));
    service
        .start_turn(source, "Read progress.".into())
        .await
        .unwrap();
    let page = tool_output(&server, 9);
    let messages = page["messages"].as_array().unwrap();
    let msg = messages.iter().find(|m| m["role"] == "thread").unwrap();
    assert_eq!(msg["origin"]["operationId"], operation);
    assert_eq!(msg["text"], "First line\nSecond <line>");
    assert!(!page.to_string().contains("private_value"));
    assert_eq!(
        service.shutdown(Instant::now() + TEST_SHUTDOWN_DEADLINE),
        []
    );
    let _ = std::fs::remove_dir_all(paths.app_data_dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn disabled_peer_tools_never_fall_back_to_a_local_thread_at_the_same_number() {
    let call = |name, args| (tool_events(name, args), Duration::ZERO);
    let answer = || (assistant_events("Done."), Duration::ZERO);
    let server = FakeServer::start(vec![
        (assistant_events("Private local answer."), Duration::ZERO),
        call("read_thread", r#"{"threadId":1,"peer":"studio"}"#),
        answer(),
        call(
            "wait_threads",
            r#"{"threads":[{"threadId":1,"peer":"studio"}],"timeoutMs":0}"#,
        ),
        answer(),
        call(
            "send_message_to_thread",
            r#"{"threadId":1,"nodeId":"missing","prompt":"never deliver"}"#,
        ),
        answer(),
    ])
    .await;
    let (service, paths) = configured_service("thread-foreign-number", &server.base_url);
    let local = service
        .create_session(AgentSessionMode::Default, None)
        .await
        .unwrap()
        .id;
    let source = service
        .create_session(AgentSessionMode::Default, None)
        .await
        .unwrap()
        .id;
    service.start_turn(local, "Private.".into()).await.unwrap();
    mode(&service, "collaborate").await;
    for index in [2, 4, 6] {
        tokio::time::timeout(TEST_WAIT, caller(&service, source))
            .await
            .expect("no local approval")
            .unwrap();
        let result = tool_output(&server, index);
        assert!(
            result["error"]
                == if index == 6 {
                    "Select a configured peer alias for a remote node"
                } else {
                    "Paired thread tools are disabled"
                },
            "{result}"
        );
        assert!(!result.to_string().contains("Private local answer."));
    }
    let shown = service.present_tool_call(
        None,
        "send_message_to_thread",
        &serde_json::json!({"threadId":1,"peer":"studio","prompt":"example"}),
        None,
    );
    assert_eq!(shown.subject.as_deref(), Some("studio · thread 1"));
    assert_eq!(service.snapshot(local).unwrap().pending_wake_events, 0);
    assert_eq!(
        service.shutdown(Instant::now() + TEST_SHUTDOWN_DEADLINE),
        []
    );
    let _ = std::fs::remove_dir_all(paths.app_data_dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_interrupted_owner_stays_paused_through_two_identical_approved_deliveries() {
    let send = |id| {
        (
            tool_events(
                "send_message_to_thread",
                &serde_json::json!({
                    "threadId":id,"prompt":"Same task."
                })
                .to_string(),
            ),
            Duration::ZERO,
        )
    };
    let answer = || (assistant_events("Confirmed."), Duration::ZERO);
    let model = FakeServer::start(vec![
        send(2),
        send(1),
        answer(),
        send(1),
        answer(),
        answer(),
    ])
    .await;
    let (service, paths) = configured_service("threads-paused", &model.base_url);
    let target = service
        .create_session(AgentSessionMode::Default, None)
        .await
        .unwrap()
        .id;
    let source = service
        .create_session(AgentSessionMode::Default, None)
        .await
        .unwrap()
        .id;
    mode(&service, "collaborate").await;
    full_access(&service, source);
    full_access(&service, target);
    let interrupted = tokio::spawn({
        let service = service.clone();
        async move { service.start_turn(target, "Delegate?".into()).await }
    });
    let (turn, generation) = tokio::time::timeout(TEST_WAIT, async {
        loop {
            let mut changes = service.core.subscribe_session_changes(target);
            if let Some(turn) = service.snapshot(target).unwrap().turn {
                return (turn.id, turn.generation);
            }
            changes.changed().await.unwrap();
        }
    })
    .await
    .expect("target turn");
    service.cancel_turn(target, turn, generation).await.unwrap();
    assert!(interrupted.await.unwrap().is_err());
    assert_eq!(service.snapshot(source).unwrap().pending_wake_events, 0);
    let mut operations = vec![];
    for index in [2, 4] {
        let request = caller(&service, source);
        request.await.unwrap();
        let result = tool_output(&model, index);
        assert_eq!(result["state"], "paused", "{result}");
        assert_eq!(result["receipt"]["delivery"], "queued");
        operations.push(
            result["receipt"]["operationId"]
                .as_str()
                .unwrap()
                .to_owned(),
        );
    }
    assert_ne!(operations[0], operations[1]);
    assert_eq!(service.snapshot(target).unwrap().pending_wake_events, 2);
    let resumed = service
        .start_turn(target, "Continue.".into())
        .await
        .unwrap();
    let input = String::from_utf8(model.requests()[5].body.clone()).unwrap();
    assert_eq!(input.matches("Message from Agent thread 2").count(), 2);
    for op in operations {
        let view = service
            .thread_progress(source, target, Some(op))
            .await
            .unwrap();
        assert_eq!(view.receipt.unwrap().turn_id, Some(resumed.turn_id.value()));
        assert_eq!(view.answer.as_deref(), Some("Confirmed."));
    }
    assert_eq!(service.snapshot(target).unwrap().pending_wake_events, 0);
    assert_eq!(
        service.shutdown(Instant::now() + TEST_SHUTDOWN_DEADLINE),
        []
    );
    let _ = std::fs::remove_dir_all(paths.app_data_dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_running_target_consumes_a_delegation_once_before_its_next_sampling_step() {
    let held = String::from_utf8(assistant_events("Working."))
        .unwrap()
        .replace(
            "data: {\"type\":\"response.completed\"",
            &format!("{HOLD}data: {{\"type\":\"response.completed\""),
        );
    let server = FakeServer::start(vec![
        (held.into_bytes(), Duration::ZERO),
        (assistant_events("Compared."), Duration::ZERO),
    ])
    .await;
    let sender_model = FakeServer::start(vec![
        (
            tool_events(
                "send_message_to_thread",
                r#"{"threadId":1,"prompt":"Compare both files."}"#,
            ),
            Duration::ZERO,
        ),
        (assistant_events("Delivered."), Duration::ZERO),
    ])
    .await;
    let (service, paths, config) = service_with_config("threads-running", |_, config| {
        configure_test_provider(config, &server.base_url, None);
        add_test_provider(config, "sender", "Sender", &sender_model.base_url);
    });
    let target = service
        .create_session(AgentSessionMode::Default, None)
        .await
        .unwrap()
        .id;
    let source = service
        .create_session(AgentSessionMode::Default, None)
        .await
        .unwrap()
        .id;
    mode(&service, "collaborate").await;
    full_access(&service, source);
    let old = service.snapshot(source).unwrap();
    service
        .set_session_model(AgentSessionModelSelectionRequest {
            session_id: source,
            generation: old.generation,
            revision: old.revision,
            provider_id: "sender".into(),
            model: "sender-model".into(),
        })
        .await
        .unwrap();
    let running = caller(&service, target);
    tokio::time::timeout(TEST_WAIT, async {
        while server.requests().is_empty() {
            tokio::time::sleep(Duration::from_millis(3)).await;
        }
    })
    .await
    .unwrap();
    let sender = caller(&service, source);
    let sessions = service.thread_sessions().await.unwrap();
    sender.await.unwrap();
    let output = tool_output(&sender_model, 1);
    assert_eq!(output["receipt"]["delivery"], "delivering", "{output}");
    let op = output["receipt"]["operationId"]
        .as_str()
        .unwrap()
        .to_string();
    let pending = service
        .thread_progress(source, target, Some(op.clone()))
        .await
        .unwrap();
    let wait = |duration, cancel| {
        sessions.wait(
            crate::service::threads::ThreadAccess::local(source),
            vec![hanafubuki_agent_app_server_protocol::threads::WaitTarget {
                thread_id: target.value(),
                after_cursor: Some(pending.cursor.clone()),
                operation_id: Some(op.clone()),
            }],
            duration,
            cancel,
        )
    };
    let cancel = hanafubuki_agent_foundation::cancellation::CancellationToken::default();
    let timeout = wait(Duration::from_millis(5), cancel.clone())
        .await
        .unwrap();
    assert!(timeout.timed_out);
    let (cancelled, ()) = tokio::join!(wait(TEST_WAIT, cancel.clone()), async {
        tokio::task::yield_now().await;
        cancel.cancel();
    });
    assert!(matches!(
        cancelled,
        Err(hanafubuki_agent_contracts::AgentToolError::Cancelled)
    ));
    let (result, ()) = tokio::join!(wait(TEST_WAIT, Default::default()), async {
        server.hold.notify_one()
    });
    assert!(!result.unwrap().timed_out);
    assert_eq!(running.await.unwrap().final_answer, "Compared.");
    assert_eq!(service.snapshot(target).unwrap().pending_wake_events, 0);
    assert_eq!(
        String::from_utf8(server.requests()[1].body.clone())
            .unwrap()
            .matches("Compare both files.")
            .count(),
        1
    );
    drop(sessions);
    assert_eq!(
        service.shutdown(Instant::now() + TEST_SHUTDOWN_DEADLINE),
        []
    );
    drop(service);
    let service = reopen_service(config, test_host(&paths), &paths);
    assert!(!service.core.is_session_loaded(target));
    let view = service
        .thread_progress(source, target, Some(op))
        .await
        .unwrap();
    assert_eq!(view.answer.as_deref(), Some("Compared."));
    assert!(!service.core.is_session_loaded(target));
    assert_eq!(
        service.shutdown(Instant::now() + TEST_SHUTDOWN_DEADLINE),
        []
    );
    let _ = std::fs::remove_dir_all(paths.app_data_dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_plan_session_retains_messages_on_reopen_and_respects_capacity_and_wake_policy() {
    use crate::service::threads::ThreadAccess;
    use hanafubuki_agent_app_server_protocol::threads::ThreadState;
    let server = FakeServer::start(vec![]).await;
    let (service, paths, config) = service_with_config("threads-plan", |_, config| {
        configure_test_provider(config, &server.base_url, None)
    });
    let target = service
        .create_session(AgentSessionMode::Plan, None)
        .await
        .unwrap()
        .id;
    let source = service
        .create_session(AgentSessionMode::Default, None)
        .await
        .unwrap()
        .id;
    mode(&service, "collaborate").await;
    assert_eq!(
        service.shutdown(Instant::now() + TEST_SHUTDOWN_DEADLINE),
        []
    );
    drop(service);

    let background = Arc::new(RecordedBackgroundEvents::default());
    let service = reopen_service_waking(config, test_host(&paths), &paths, background.clone());
    let sessions = service.thread_sessions().await.unwrap();
    let access = ThreadAccess::local(source);
    assert!(sessions.destination(&access, source).await.is_err());
    let view = sessions.destination(&access, target).await.unwrap();
    assert_eq!(view.state, ThreadState::Plan);
    assert!(!service.core.is_session_loaded(target));
    let cancel = hanafubuki_agent_foundation::cancellation::CancellationToken::default();
    let send = |n: usize| {
        sessions.send(
            view.clone(),
            AgentThreadOrigin {
                node_id: None,
                thread_id: source,
                turn_id: AgentTurnId::new(10),
                call_id: format!("call-{n}"),
                operation_id: n.to_string(),
            },
            "Same text".into(),
            &cancel,
        )
    };
    let limit = hanafubuki_agent_kernel::MAXIMUM_QUEUED_WAKE_MESSAGES;
    for n in 0..limit {
        send(n).await.unwrap();
    }
    send(0).await.unwrap();
    assert!(send(limit)
        .await
        .unwrap_err()
        .to_string()
        .contains("unread wake messages"));
    service
        .write_settings(AgentSettingsPatch {
            wake_on_background_tasks: Some(false),
            ..Default::default()
        })
        .await
        .unwrap();
    assert!(send(limit)
        .await
        .unwrap_err()
        .to_string()
        .contains("wakeOnBackgroundTasks"));
    let snapshot = service.snapshot(target).unwrap();
    assert_eq!(snapshot.pending_wake_events, limit);
    assert_eq!(snapshot.mode, AgentSessionMode::Plan);
    assert_eq!(background.woken(target), 0);
    drop(sessions);
    assert_eq!(
        service.shutdown(Instant::now() + TEST_SHUTDOWN_DEADLINE),
        []
    );
    let _ = std::fs::remove_dir_all(paths.app_data_dir);
}

#[tokio::test(flavor = "multi_thread")]
async fn management_uses_the_current_workspace_and_limits_forks_to_completed_turns() {
    let actions = [
        ("create_thread", json!({"prompt":"Begin later."})),
        ("fork_thread", json!({"threadId":1})),
        (
            "set_thread_title",
            json!({"threadId":4,"title":"A review branch"}),
        ),
        ("set_thread_archived", json!({"threadId":4,"archived":true})),
        ("list_archived_threads", json!({})),
        (
            "set_thread_archived",
            json!({"threadId":4,"archived":false}),
        ),
        (
            "wait_threads",
            json!({"threads":[{"threadId":1},{"threadId":4}],"timeoutMs":0}),
        ),
        (
            "set_thread_title",
            json!({"threadId":4,"title":"Withdrawn"}),
        ),
    ];
    let mut responses = vec![(assistant_events("Result before fork."), Duration::ZERO)];
    for (tool, args) in &actions {
        responses.push((tool_events(tool, &args.to_string()), Duration::ZERO));
        responses.push((assistant_events("Checked."), Duration::ZERO));
    }
    let server = FakeServer::start(responses).await;
    let (service, paths) = configured_service("threads-manage", &server.base_url);
    let target = service
        .create_session(AgentSessionMode::Default, None)
        .await
        .unwrap()
        .id;
    let source = service
        .create_session(AgentSessionMode::Default, None)
        .await
        .unwrap()
        .id;
    service
        .start_turn(target, "Before fork".into())
        .await
        .unwrap();
    mode(&service, "manage").await;
    service
        .write_settings(AgentSettingsPatch {
            wake_on_background_tasks: Some(false),
            ..Default::default()
        })
        .await
        .unwrap();
    full_access(&service, source);
    for (index, (_op, _)) in actions.iter().enumerate() {
        if index == 7 {
            mode(&service, "reference").await;
        }
        let task = caller(&service, source);
        task.await.unwrap();
        let out = tool_output(&server, 2 + index * 2);
        match index {
            0 => {
                assert_eq!(out["threadId"], 3, "{out}");
                assert!(out["deliveryError"]
                    .as_str()
                    .unwrap()
                    .contains("wakeOnBackgroundTasks"));
                assert!(out["receipt"].is_null());
                assert_eq!(
                    out["workspace"],
                    service.session_summary(source).unwrap().cwd.unwrap()
                );
                service
                    .write_settings(AgentSettingsPatch {
                        wake_on_background_tasks: Some(true),
                        ..Default::default()
                    })
                    .await
                    .unwrap();
            }
            1 => {
                assert_eq!(out["threadId"], 4, "{out}");
                let fork = service.snapshot(AgentSessionId::new(4)).unwrap();
                assert_eq!(fork.forked_from_session_id, Some(target));
                assert_eq!(fork.pending_wake_events, 0);
                assert!(fork.turn.is_none());
            }
            2 => assert_eq!(out["title"], "A review branch", "{out}"),
            3 => assert_eq!(out["state"], "archived", "{out}"),
            4 => assert_eq!(out["threads"][0]["threadId"], 4, "{out}"),
            5 => assert_eq!(out["state"], "idle", "{out}"),
            6 => {
                assert_eq!(out["threads"][0]["answer"], "Result before fork.", "{out}");
                assert!(out["threads"][1]["answer"].is_null());
            }
            _ => assert_eq!(
                service
                    .session_summary(AgentSessionId::new(4))
                    .unwrap()
                    .title
                    .unwrap()
                    .value,
                "A review branch"
            ),
        }
    }
    assert_eq!(
        service.shutdown(Instant::now() + TEST_SHUTDOWN_DEADLINE),
        []
    );
    let _ = std::fs::remove_dir_all(paths.app_data_dir);
}
