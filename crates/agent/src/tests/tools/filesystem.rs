use super::*;
use serde_json::Value;

#[tokio::test]
async fn direct_file_read_is_unreviewed_and_returns_bounded_content() {
    let file = std::env::current_dir().unwrap().join("Cargo.toml");
    let arguments = json!({
        "path": file.to_string_lossy(),
        "offset": 1,
        "limit": 1
    })
    .to_string();
    let server = FakeServer::start(vec![
        (tool_events("read_file", &arguments), Duration::ZERO),
        (assistant_events("The file was read."), Duration::ZERO),
    ])
    .await;
    let (service, paths) = configured_service("approved-file-read", &server.base_url);
    let session = service
        .create_session(AgentSessionMode::Default, None)
        .await
        .unwrap();
    assert_eq!(
        service
            .start_turn(session.id, "Read the exact file.".to_string().into())
            .await
            .unwrap()
            .final_answer,
        "The file was read."
    );
    assert!(!service
        .events_since(session.id, None)
        .unwrap()
        .events
        .iter()
        .any(|event| matches!(event.kind, AgentEventKind::ApprovalRequested { .. })));
    let second: Value = serde_json::from_slice(&server.requests()[1].body).unwrap();
    let output = second["input"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["type"] == "function_call_output")
        .unwrap()
        .to_string();
    assert!(
        output.contains("[package"),
        "unexpected file output: {output}"
    );
    assert!(output.contains("offset="), "expected paging note: {output}");
    assert!(!output.contains("bounded content"));
    assert_presented(&service, session.id, &file.to_string_lossy());
    assert_eq!(
        service.shutdown(Instant::now() + TEST_SHUTDOWN_DEADLINE),
        []
    );
    let _ = std::fs::remove_dir_all(paths.app_data_dir);
}

/// The call's header names its file from its start, and the finished call
/// is shown as the file's text, read back from history. A presenter reads
/// the arguments as the tool would; a tool without one shows its output.
fn assert_presented(
    service: &AgentApplicationService,
    session_id: hanafubuki_agent_kernel::AgentSessionId,
    path: &str,
) {
    let events = service.events_since(session_id, None).unwrap().events;
    let (call_id, subject) = events
        .iter()
        .find_map(|event| match &event.kind {
            AgentEventKind::ToolStarted {
                call_id,
                presentation,
                ..
            } => Some((call_id.clone(), presentation.subject.clone())),
            _ => None,
        })
        .unwrap();
    assert_eq!(subject.as_deref(), Some(path));

    let shown = service.tool_display(session_id, &call_id).unwrap().unwrap();
    assert_eq!(shown.subject.as_deref(), Some(path));
    let Some(crate::AgentToolDisplay::FileRead {
        start_line,
        text,
        truncated,
        ..
    }) = shown.display
    else {
        panic!("a read shows its text: {:?}", shown.display);
    };
    assert_eq!((start_line, truncated), (Some(1), true));
    assert!(
        text.starts_with("[package") || text.starts_with("\n[package"),
        "{text}"
    );
    assert_eq!(
        service.tool_display(session_id, "no-such-call").unwrap(),
        None
    );

    // `session_id` is an integer in `write_stdin`'s schema.
    let poll = json!({ "session_id": "3", "chars": null });
    assert_eq!(
        service
            .present_tool_call(None, "write_stdin", &poll, None)
            .subject
            .as_deref(),
        Some("session 3")
    );
    let unknown = hanafubuki_agent_tool_contracts::ToolOutput::structured(
        json!({ "status": "ok", "items": [1, 2] }),
        false,
    );
    assert_eq!(
        service.present_tool_call(
            None,
            "not_a_tool",
            &poll,
            Some((&unknown, &Default::default()))
        ),
        crate::AgentToolCallDisplay {
            group: None,
            subject: None,
            display: Some(crate::AgentToolDisplay::Text {
                text: json!({"status":"ok", "items":[1,2]}).to_string()
            }),
        }
    );
}

/// A history recorded by the earlier byte-paging `read_file` (both its
/// arguments and its `file_read` result JSON) opens, presents and keeps
/// conversing after a restart.
#[tokio::test(flavor = "multi_thread")]
async fn legacy_read_file_history_opens_presents_and_continues_after_restart() {
    use crate::test_support::{reopen_service, shutdown_service, test_host};

    let work = tempfile::tempdir().unwrap();
    let file = work.path().join("note.txt");
    std::fs::write(&file, "alpha\nbeta\ngamma\n").unwrap();
    let arguments = json!({
        "path": file.to_string_lossy(),
        "offset": 0,
        "startLine": 2,
        "endLine": 2,
        "maxBytes": 64,
        "lineNumbers": false
    })
    .to_string();
    let server = FakeServer::start(vec![
        (tool_events("read_file", &arguments), Duration::ZERO),
        (assistant_events("First read done."), Duration::ZERO),
        (assistant_events("Continued cleanly."), Duration::ZERO),
    ])
    .await;
    let (service, paths, config) = service_with_config("legacy-read-replay", |_, config| {
        configure_test_provider(config, &server.base_url, None);
    });
    let session = service
        .create_session(AgentSessionMode::Default, None)
        .await
        .unwrap();
    service
        .start_turn(session.id, "Read line 2.".into())
        .await
        .unwrap();
    let call_id = service
        .events_since(session.id, None)
        .unwrap()
        .events
        .into_iter()
        .find_map(|event| match event.kind {
            AgentEventKind::ToolStarted { call_id, .. } => Some(call_id),
            _ => None,
        })
        .unwrap();
    shutdown_service(service).await;

    // Rewrite the recorded call and output to the shapes an older build wrote.
    let history_root = hanafubuki_agent_history::AgentHistoryPaths::under(
        crate::AgentStoragePaths::under(paths.data_dir.join("agent-test")).history_root,
    );
    let mut stack = vec![history_root.root.clone()];
    let mut rollout = None;
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path);
            } else if path
                .file_name()
                .unwrap()
                .to_string_lossy()
                .ends_with(&format!("-{}.jsonl", session.id))
            {
                rollout = Some(path);
            }
        }
    }
    let rollout = rollout.expect("session rollout");
    let rewritten: Vec<String> = std::fs::read_to_string(&rollout)
        .unwrap()
        .lines()
        .map(|line| {
            let mut value: Value = serde_json::from_str(line).unwrap();
            rewrite_legacy_call(&mut value, &call_id, &arguments);
            serde_json::to_string(&value).unwrap()
        })
        .collect();
    std::fs::write(&rollout, rewritten.join("\n") + "\n").unwrap();
    for suffix in ["", "-wal", "-shm"] {
        let file = std::path::PathBuf::from(format!(
            "{}{}",
            history_root.sqlite_database.display(),
            suffix
        ));
        if file.exists() {
            std::fs::remove_file(file).unwrap();
        }
    }

    let restarted = reopen_service(config, test_host(&paths), &paths);
    restarted.open_session(session.id, 50).unwrap();
    let continued = restarted
        .start_turn(session.id, "Continue.".into())
        .await
        .unwrap();
    assert_eq!(continued.final_answer, "Continued cleanly.");
    let shown = restarted
        .tool_display(session.id, &call_id)
        .unwrap()
        .expect("legacy read display");
    let Some(crate::AgentToolDisplay::FileRead {
        text, start_line, ..
    }) = shown.display
    else {
        panic!("legacy read shows as a file read: {shown:?}");
    };
    assert!(text.contains("beta"), "{text}");
    assert_eq!(start_line, Some(2));

    assert!(restarted
        .shutdown(Instant::now() + TEST_SHUTDOWN_DEADLINE)
        .is_empty());
    let _ = std::fs::remove_dir_all(paths.app_data_dir);
}

fn rewrite_legacy_call(value: &mut Value, call_id: &str, arguments: &str) {
    if let Some(items) = value
        .get_mut("payload")
        .and_then(|p| p.get_mut("historyMutations"))
        .and_then(Value::as_array_mut)
    {
        for mutation in items {
            let item = &mut mutation["item"];
            match item["content"]["type"].as_str() {
                Some("tool_call") if item["content"]["callId"] == call_id => {
                    item["content"]["arguments"] = serde_json::from_str(arguments).unwrap();
                }
                Some("tool_output") if item["content"]["callId"] == call_id => {
                    item["content"]["output"] = serde_json::to_value(
                        hanafubuki_agent_tool_contracts::ToolOutput::structured(
                            json!({
                                "type": "file_read",
                                "path": "note.txt",
                                "content": "beta\n",
                                "sha256": "00",
                                "offset": 6,
                                "startLine": 2,
                                "nextOffset": 11,
                                "bytes": 5,
                                "totalBytes": 17,
                                "truncated": false
                            }),
                            false,
                        ),
                    )
                    .unwrap();
                }
                _ => {}
            }
        }
    }
}
