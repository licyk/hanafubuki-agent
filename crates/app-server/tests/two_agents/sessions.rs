use super::*;

#[tokio::test(flavor = "multi_thread")]
async fn a_chunked_image_is_stored_and_sent_by_the_served_session() {
    use base64::{engine::general_purpose::STANDARD, Engine};
    use hanafubuki_agent_app_server_protocol::{
        images::{ImageDetail, ImageInput, IMAGE_CHUNK_BYTES},
        method::METHOD_SESSION_PROMPT,
        payload::{ContentBlock, SessionPromptParams, SessionPromptResult},
    };
    let server = served("server-upload", &["Received the image."]).await;
    let client = client(server.address);
    client.connect().await.unwrap();
    let session = client.create_session(None, None).await.unwrap();
    let mut png = STANDARD.decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=").unwrap();
    png.resize(IMAGE_CHUNK_BYTES + 1, 0);
    let image = client
        .upload_image(session, "from-clipboard.png", ImageDetail::Auto, &png)
        .await
        .unwrap();
    assert_eq!(image.source_session_id, session);
    assert_eq!((image.width, image.height), (1, 1));
    let preview = client.preview_image(session, image.clone()).await.unwrap();
    let bytes = STANDARD
        .decode(preview.strip_prefix("data:image/png;base64,").unwrap())
        .unwrap();
    assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
    let other = client.create_session(None, None).await.unwrap();
    assert!(client.preview_image(other, image.clone()).await.is_err());
    client.drive(session);
    let mut events = client.subscribe().unwrap();
    let _: SessionPromptResult = client
        .request(
            METHOD_SESSION_PROMPT,
            &SessionPromptParams {
                session_id: session,
                time_zone: None,
                content_blocks: vec![
                    ContentBlock::Text {
                        text: "Describe this.".into(),
                    },
                    ContentBlock::Image {
                        image: ImageInput::Attachment { attachment: image },
                    },
                ],
            },
        )
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            if let RemoteEvent::SessionEvent { event, .. } = events.recv().await.unwrap() {
                match event["kind"]["type"].as_str() {
                    Some("turn_completed") => break,
                    Some("turn_failed" | "turn_cancelled") => panic!("turn ended: {event}"),
                    _ => {}
                }
            }
        }
    })
    .await
    .unwrap();
    assert!(server
        ._model
        .requests()
        .iter()
        .any(|req| String::from_utf8_lossy(&req.body).contains("data:image/")));
    client.disconnect();
    server.listening.stop();
    shutdown_service(server.service).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn manual_compaction_reads_the_prompt_file_from_the_server_workspace() {
    use hanafubuki_agent::{
        AgentCompactionOutcome, AgentCompactionStatus, SettingChange, SettingWriteOp, SettingsWrite,
    };
    use hanafubuki_agent_app_server_protocol::{
        method,
        payload::{FsRootsResult, SessionVersion, VersionedSessionParams},
    };
    let server = served(
        "app-server-manual-compaction",
        &["The answer is recorded.", "Summary of the remote work."],
    )
    .await;
    let client = client(server.address);
    client.connect().await.unwrap();
    let session = client.create_session(None, None).await.unwrap();
    drive(&client, session, "Begin a conversation.").await;
    let roots: FsRootsResult =
        serde_json::from_value(client.fs_roots(Some(session)).await.unwrap()).unwrap();
    let text = "Preserve the server's open tasks";
    std::fs::write(Path::new(&roots.roots[0]).join("summary.md"), text).unwrap();
    client
        .settings_write(
            serde_json::to_value(SettingsWrite {
                changes: vec![SettingChange {
                    key: "compaction.promptFile".into(),
                    op: SettingWriteOp::Set("summary.md".into()),
                }],
            })
            .unwrap(),
        )
        .await
        .unwrap();
    let read = &client.resume(session).await.unwrap()["snapshot"];
    let params = VersionedSessionParams {
        session_id: session,
        expected: SessionVersion {
            generation: read["generation"].as_u64().unwrap(),
            revision: read["revision"].as_u64().unwrap(),
        },
    };
    let outcome: AgentCompactionOutcome = client
        .request(method::METHOD_SESSION_COMPACT, &params)
        .await
        .unwrap();
    assert_eq!(outcome.compaction.status, AgentCompactionStatus::Completed);
    let body: serde_json::Value = {
        let requests = server._model.requests.lock().unwrap();
        serde_json::from_slice(&requests.last().unwrap().body).unwrap()
    };
    assert_eq!(
        body["input"].as_array().unwrap().last().unwrap()["content"][0]["text"],
        text
    );
    client.disconnect();
    server.listening.stop();
    shutdown_service(server.service).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn live_tool_details_and_paged_replay_use_the_same_server_presenter() {
    use hanafubuki_agent::{
        AgentHistorySortDirection, AgentPresentedPage, AgentSessionId, AgentToolCallDisplay,
        AgentToolDisplay, AgentTranscriptEntry, AgentTranscriptPageRequest,
    };
    use hanafubuki_agent_app_server_protocol::{method, payload::ToolDisplayParams};
    let server=serve_responses("app-server-presenter",vec![
        (hanafubuki_agent::test_support::tool_events("update_plan",r#"{"explanation":"Track remote work","plan":[{"step":"Verify","status":"completed"}]}"#),Duration::ZERO),
        (assistant_events("The answer is ready."),Duration::ZERO)
    ]).await;
    let client = client(server.address);
    client.connect().await.unwrap();
    let id = client.create_session(None, None).await.unwrap();
    drive(&client, id, "Track the work").await;
    let snapshot = server.service.snapshot(AgentSessionId::new(id)).unwrap();
    let mut params = ToolDisplayParams {
        session_id: id,
        turn_id: snapshot.turn.map(|t| t.id.value()),
        call_id: "call-tool".into(),
    };
    let live: AgentToolCallDisplay = client
        .request(method::METHOD_HISTORY_TOOL_DISPLAY, &params)
        .await
        .unwrap();
    assert!(
        matches!(&live.display,Some(AgentToolDisplay::TaskPlan{explanation:Some(note),..}) if note=="Track remote work")
    );
    params.turn_id = Some(params.turn_id.unwrap() + 1);
    let missing: Option<AgentToolCallDisplay> = client
        .request(method::METHOD_HISTORY_TOOL_DISPLAY, &params)
        .await
        .unwrap();
    assert!(missing.is_none());
    let mut request = AgentTranscriptPageRequest {
        session_id: AgentSessionId::new(id),
        page_size: 1,
        cursor: None,
        direction: AgentHistorySortDirection::Descending,
        through_revision: Some(snapshot.revision),
    };
    loop {
        let page: AgentPresentedPage = client
            .request(method::METHOD_HISTORY_PRESENTED_PAGE, &request)
            .await
            .unwrap();
        if let Some(AgentTranscriptEntry::Tool { display, .. }) = page.items.first() {
            assert_eq!(display, &live.display);
            break;
        }
        request.cursor = Some(
            page.older_cursor
                .expect("the tool call is on an older page"),
        );
    }
    client.disconnect();
    server.listening.stop();
    shutdown_service(server.service).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn export_and_copy_read_the_server_history_and_publish_files_without_replacing_them() {
    use hanafubuki_agent_app_server_protocol::{
        method,
        payload::{SessionExportFileParams, SessionIdParams},
    };
    let server = served("export-server", &["An answer from the remote model."]).await;
    let client = client(server.address);
    client.connect().await.unwrap();
    let id = client.create_session(None, None).await.unwrap();
    let workspace = test_paths("export-workspace");
    client
        .set_working_directory(id, &workspace.managed_instances_dir.to_string_lossy())
        .await
        .unwrap();
    let answer = drive(&client, id, "What is the answer?").await;
    let session = SessionIdParams { session_id: id };
    assert_eq!(
        client
            .request::<_, Option<String>>(method::METHOD_SESSION_LAST_ANSWER, &session)
            .await
            .unwrap()
            .as_deref(),
        Some(answer.as_str())
    );
    let markdown: String = client
        .request(method::METHOD_SESSION_EXPORT, &session)
        .await
        .unwrap();
    let suggested: std::path::PathBuf = client
        .request(method::METHOD_SESSION_EXPORT_PATH, &session)
        .await
        .unwrap();
    assert!(suggested.ends_with(format!("hanafubuki-agent-session-{id}.md")));
    let params = SessionExportFileParams {
        session_id: id,
        path: "conversation.md".into(),
    };
    let saved: std::path::PathBuf = client
        .request(method::METHOD_SESSION_EXPORT_FILE, &params)
        .await
        .unwrap();
    assert!(markdown.contains("What is the answer?") && markdown.contains(&answer));
    let path = workspace.managed_instances_dir.join("conversation.md");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), markdown);
    assert_eq!(std::fs::read_to_string(saved).unwrap(), markdown);
    std::fs::write(&path, "User edits").unwrap();
    assert!(client
        .request::<_, String>(method::METHOD_SESSION_EXPORT_FILE, &params)
        .await
        .is_err());
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "User edits");
    client.disconnect();
    server.listening.stop();
    shutdown_service(server.service).await;
    std::fs::remove_dir_all(workspace.app_data_dir).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_saved_side_chat_reopens_on_the_server_and_keeps_its_own_prompt() {
    use hanafubuki_agent::{AgentSessionRuntimeSnapshot, AgentSessionSummary};
    use hanafubuki_agent_app_server_protocol::{
        method,
        payload::{SessionIdParams, SideCloseParams, SideCreateParams, SidePromptParams},
    };
    let server = served("saved-side", &["Parent answer.", "Side answer."]).await;
    let first = client(server.address);
    first.connect().await.unwrap();
    let root = first.create_session(None, None).await.unwrap();
    drive(&first, root, "Parent task").await;
    let side: AgentSessionRuntimeSnapshot = first
        .request(
            method::METHOD_SIDE_CREATE,
            &SideCreateParams {
                session_id: root,
                saved: true,
            },
        )
        .await
        .unwrap();
    let side_id = side.id.value();
    let page: hanafubuki_agent::AgentSessionPage = serde_json::from_value(
        first
            .list_sessions(serde_json::json!({"parent": {"childrenOf": root}}))
            .await
            .unwrap(),
    )
    .unwrap();
    assert!(page.sessions.iter().any(|s| s.session_id == side.id));
    assert!(page
        .sessions
        .iter()
        .all(|s| s.parent_session_id == Some(hanafubuki_agent::AgentSessionId::new(root))));
    let params = SidePromptParams {
        session_id: root,
        side_id,
    };
    assert!(first
        .request::<_, Option<(String, bool)>>(method::METHOD_SIDE_PROMPT, &params)
        .await
        .unwrap()
        .is_none());
    drive(&first, side_id, "Side question").await;
    first.disconnect();
    let second = client(server.address);
    second.connect().await.unwrap();
    second.resume(root).await.unwrap();
    let rows: Vec<AgentSessionSummary> = second
        .request(
            method::METHOD_SIDE_LIST,
            &SessionIdParams { session_id: root },
        )
        .await
        .unwrap();
    assert_eq!(rows[0].session_id, side.id);
    assert_eq!(
        second
            .request::<_, Option<(String, bool)>>(method::METHOD_SIDE_PROMPT, &params)
            .await
            .unwrap(),
        Some(("Side question".into(), false))
    );
    let other = second.create_session(None, None).await.unwrap();
    assert!(second
        .request::<_, Option<(String, bool)>>(
            method::METHOD_SIDE_PROMPT,
            &SidePromptParams {
                session_id: other,
                side_id
            }
        )
        .await
        .is_err());
    second.resume(side_id).await.unwrap();
    second
        .request::<_, ()>(
            method::METHOD_SIDE_CLOSE,
            &SideCloseParams {
                session_id: side_id,
                archive: true,
            },
        )
        .await
        .unwrap();
    let rows: Vec<AgentSessionSummary> = second
        .request(
            method::METHOD_SIDE_LIST,
            &SessionIdParams { session_id: root },
        )
        .await
        .unwrap();
    assert!(rows.is_empty());
    second.disconnect();
    server.listening.stop();
    shutdown_service(server.service).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_session_center_observes_without_taking_control_and_edits_the_chosen_session() {
    use hanafubuki_agent::{
        AgentLiveSession, AgentSessionId, AgentSessionRuntimeSnapshot,
        AgentSessionTitleRenameRequest,
    };
    use hanafubuki_agent_app_server_protocol::method;
    let server = served("session-center", &["Here is the first answer."]).await;
    let first = client(server.address);
    first.connect().await.unwrap();
    let id = first.create_session(None, None).await.unwrap();
    drive(&first, id, "First exchange").await;
    let center = client(server.address);
    center.connect().await.unwrap();
    let active: Vec<AgentLiveSession> = center
        .request(method::METHOD_SESSION_LIVE, &())
        .await
        .unwrap();
    assert!(active.iter().any(|row| row.session_id.value() == id));
    let grouped: hanafubuki_agent::AgentProjectPage = serde_json::from_value(
        center
            .list_sessions(serde_json::json!({"includeProjects":true}))
            .await
            .unwrap(),
    )
    .unwrap();
    let cwd = grouped
        .page
        .sessions
        .iter()
        .find(|s| s.session_id.value() == id)
        .unwrap()
        .cwd
        .as_ref()
        .unwrap();
    assert!(grouped.places.contains_key(cwd));
    let first_snapshot: AgentSessionRuntimeSnapshot =
        serde_json::from_value(first.snapshot(id).await.unwrap()).unwrap();
    assert_eq!(first_snapshot.id.value(), id);
    center.resume(id).await.unwrap();
    let renamed: AgentSessionRuntimeSnapshot = center
        .request(
            method::METHOD_SESSION_RENAME,
            &AgentSessionTitleRenameRequest {
                session_id: AgentSessionId::new(id),
                generation: first_snapshot.generation,
                revision: first_snapshot.revision,
                title: "From the command center".into(),
            },
        )
        .await
        .unwrap();
    assert_eq!(renamed.title.unwrap().value, "From the command center");
    // Shared control: another connection subscribed beside first, and only
    // exclusive control stops first from writing.
    center
        .set_session_control(
            id,
            hanafubuki_agent_app_server_protocol::payload::SessionControlMode::Exclusive,
        )
        .await
        .unwrap();
    assert!(first.delete(id).await.is_err());
    center.archive(id).await.unwrap();
    let mut first_events = first.subscribe().unwrap();
    center.disconnect();
    // The controller left; the session is shared again once the server
    // has seen the connection go.
    wait_for(
        &mut first_events,
        "the session's return to shared control",
        |event| {
            matches!(event, RemoteEvent::SessionControlChanged { session_id, can_write: true, .. }
            if session_id == &id.to_string())
        },
    )
    .await;
    first.resume(id).await.unwrap();
    first.restore(id).await.unwrap();
    let rows = first
        .list_sessions(serde_json::json!({"search":"From the command center"}))
        .await
        .unwrap();
    assert_eq!(rows["sessions"][0]["sessionId"], id);
    first.delete(id).await.unwrap();
    assert!(first.resume(id).await.is_err());
    first.disconnect();
    server.listening.stop();
    shutdown_service(server.service).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn interface_state_merges_marks_and_mentions_from_independent_connections() {
    use hanafubuki_agent::{AgentInterfacePatch, AgentInterfaceState, AgentSessionId};
    use hanafubuki_agent_app_server_protocol::method::{
        METHOD_INTERFACE_PATCH, METHOD_INTERFACE_STATE,
    };
    let server = served("interface-state", &[]).await;
    let first = client(server.address);
    let second = client(server.address);
    first.connect().await.unwrap();
    second.connect().await.unwrap();
    let one = AgentSessionId::new(first.create_session(None, None).await.unwrap());
    let two = AgentSessionId::new(second.create_session(None, None).await.unwrap());
    let a = AgentInterfacePatch {
        pinned: vec![(one, true)],
        mention: Some("skill://one".into()),
        ..Default::default()
    };
    let b = AgentInterfacePatch {
        hidden: vec![(two, true)],
        command: Some("model".into()),
        seen: vec![(one, Some(123))],
        ..Default::default()
    };
    let (a, b) = tokio::join!(
        first.request::<_, ()>(METHOD_INTERFACE_PATCH, &a),
        second.request::<_, ()>(METHOD_INTERFACE_PATCH, &b)
    );
    a.unwrap();
    b.unwrap();
    first.disconnect();
    first.connect().await.unwrap();
    let state: AgentInterfaceState = first.request(METHOD_INTERFACE_STATE, &()).await.unwrap();
    assert!(state.agents.pinned.contains(&one));
    assert!(state.agents.hidden.contains(&two));
    assert_eq!(state.agents.seen[&one], 123);
    assert_eq!(state.mention_usage, ["skill://one"]);
    assert_eq!(state.command_usage, ["model"]);
    first.disconnect();
    second.disconnect();
    server.listening.stop();
    shutdown_service(server.service).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_remote_fresh_implementation_claims_the_committed_plan_once() {
    use hanafubuki_agent_app_server_protocol::plan::{ImplementPlanParams, PlanTarget};
    let server = served(
        "implement-plan",
        &[
            "<proposed_plan>\nTest the change.\n</proposed_plan>",
            "Implemented.",
        ],
    )
    .await;
    let client = client(server.address);
    client.connect().await.unwrap();
    let source = client.create_session(Some("plan"), None).await.unwrap();
    let mut events = client.subscribe().unwrap();
    client.prompt(source, "Plan the change").await.unwrap();
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            if let RemoteEvent::SessionEvent { event, .. } = events.recv().await.unwrap() {
                if event["kind"]["type"] == "turn_completed" {
                    break;
                }
            }
        }
    })
    .await
    .unwrap();
    let source_snapshot = client.snapshot(source).await.unwrap();
    let request = ImplementPlanParams {
        session_id: source,
        generation: source_snapshot["generation"].as_u64().unwrap(),
        revision: source_snapshot["revision"].as_u64().unwrap(),
        message_id: source_snapshot["implementablePlan"].as_u64().unwrap(),
        target: PlanTarget::Fresh,
    };
    let other = super::client(server.address);
    other.connect().await.unwrap();
    assert!(other.implement_plan(&request).await.is_err());
    let accepted = client.implement_plan(&request).await.unwrap();
    assert_ne!(accepted.session_id, source);
    assert_eq!(client.snapshot(source).await.unwrap()["mode"], "plan");
    assert_eq!(
        client.snapshot(accepted.session_id).await.unwrap()["mode"],
        "default"
    );
    assert!(client.implement_plan(&request).await.is_err());
    other.resume(source).await.unwrap();
    assert_eq!(
        other.snapshot(source).await.unwrap()["implementablePlan"],
        request.message_id
    );
    other.resume(accepted.session_id).await.unwrap();
    assert_eq!(
        other.snapshot(accepted.session_id).await.unwrap()["mode"],
        "default"
    );
    assert!(client.implement_plan(&request).await.is_err());
    other.disconnect();
    client.disconnect();
    server.listening.stop();
    shutdown_service(server.service).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn trajectory_reads_follow_control_and_reject_invisible_detail_keys() {
    use hanafubuki_agent::{
        trajectory::{
            DetailSection, TrajectoryDetail, TrajectoryDetailRequest, TrajectoryPage,
            TrajectoryPageRequest,
        },
        AgentSessionId,
    };
    use hanafubuki_agent_app_server_protocol::method::{
        METHOD_SESSION_TRAJECTORY_DETAIL as DETAIL, METHOD_SESSION_TRAJECTORY_PAGE as PAGE,
    };
    let server = served("trajectory-control", &["Visible answer."]).await;
    let first = client(server.address);
    let other = client(server.address);
    assert!(first.connect().await.unwrap().server.trajectory);
    other.connect().await.unwrap();
    let id = first.create_session(None, None).await.unwrap();
    let other_id = other.create_session(None, None).await.unwrap();
    drive(&first, id, "original").await;
    let mut query = TrajectoryPageRequest::latest(AgentSessionId::new(id), 32);
    let page: TrajectoryPage = first.request(PAGE, &query).await.unwrap();
    query.history.through_revision = Some(page.through_revision);
    query.end_ordinal = page.end_ordinal;
    let key = page
        .rows
        .iter()
        .find(|r| r.preview == "Visible answer.")
        .unwrap()
        .key;
    let mut detail = TrajectoryDetailRequest {
        page: query.clone(),
        key,
        section: DetailSection::Output,
        offset: 0,
    };
    assert!(other
        .request::<_, TrajectoryDetail>(DETAIL, &detail)
        .await
        .unwrap_err()
        .contains("does not follow"));
    let mut forged = serde_json::to_value(&query).unwrap();
    forged["history"]["admin"] = true.into();
    assert!(first
        .request::<_, TrajectoryPage>(PAGE, &forged)
        .await
        .is_err());
    first.drive(id);
    let mut events = first.subscribe().unwrap();
    other.resume(id).await.unwrap();
    // Shared: both connections follow the session and read it, and the
    // first is not displaced by the second joining.
    assert_eq!(
        other
            .request::<_, TrajectoryDetail>(DETAIL, &detail)
            .await
            .unwrap()
            .text,
        "Visible answer."
    );
    assert_eq!(
        first
            .request::<_, TrajectoryDetail>(DETAIL, &detail)
            .await
            .unwrap()
            .text,
        "Visible answer."
    );
    // Exclusive control moves to the second: the first is told, reads on,
    // and may no longer write.
    other
        .set_session_control(
            id,
            hanafubuki_agent_app_server_protocol::payload::SessionControlMode::Exclusive,
        )
        .await
        .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(15), async {
        loop {
            if let RemoteEvent::SessionControlChanged {
                session_id,
                can_write,
                ..
            } = events.recv().await.unwrap()
            {
                assert_eq!(session_id, id.to_string());
                assert!(!can_write);
                break;
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(
        first
            .request::<_, TrajectoryPage>(PAGE, &query)
            .await
            .unwrap()
            .rows
            .iter()
            .filter(|row| row.preview == "Visible answer.")
            .count(),
        1
    );
    assert!(first
        .request::<_, TrajectoryDetail>(DETAIL, &detail)
        .await
        .is_ok());
    assert!(first
        .set_session_mode(id, "plan")
        .await
        .unwrap_err()
        .contains("read-only"));
    detail.key.source = AgentSessionId::new(other_id);
    assert!(other
        .request::<_, TrajectoryDetail>(DETAIL, &detail)
        .await
        .is_err());
    assert_eq!(server._model.requests().len(), 1);
    first.disconnect();
    other.disconnect();
    server.listening.stop();
    shutdown_service(server.service).await;
}

/// A connection that resumed a session follows the sub-agents of its tree
/// without resuming each: `session/events` on a sub-agent's session answers,
/// though the follow window that the child's events opened is closed once it
/// finished. A session outside the tree is still refused.
#[tokio::test(flavor = "multi_thread")]
async fn a_connection_follows_a_finished_subagent_through_its_root() {
    use hanafubuki_agent::{AgentSubagentState, AgentTaskView};
    use hanafubuki_agent_app_server_protocol::{
        method::METHOD_BACKGROUND_TASK_VIEW, payload::SessionIdParams,
    };
    let assignment =
        serde_json::json!({"task_name":"counter","message":"Count the files.","fork_turns":"none"})
            .to_string();
    let server = serve_responses(
        "follow-child",
        vec![
            (
                hanafubuki_agent::test_support::tool_calls_events(&[
                    ("spawn", "spawn_agent", &assignment),
                    ("wait", "wait_agent", r#"{"timeout_ms":20000}"#),
                ]),
                Duration::ZERO,
            ),
            (assistant_events("Twelve files."), Duration::ZERO),
            (assistant_events("The count is twelve."), Duration::ZERO),
        ],
    )
    .await;
    let first = client(server.address);
    first.connect().await.unwrap();
    let root = first.create_session(None, None).await.unwrap();
    drive(&first, root, "Delegate the file count.").await;
    let view: AgentTaskView = first
        .request(
            METHOD_BACKGROUND_TASK_VIEW,
            &SessionIdParams { session_id: root },
        )
        .await
        .unwrap();
    let child = &view.tasks.agents[0];
    assert_eq!(child.status, AgentSubagentState::Idle);
    assert_eq!(child.parent_session_id.value(), root);
    // The root is what this connection resumed; the child never was.
    assert!(first.events(child.session_id.value(), None).await.is_ok());
    let stranger = client(server.address);
    stranger.connect().await.unwrap();
    let foreign = stranger.create_session(None, None).await.unwrap();
    assert!(first
        .events(foreign, None)
        .await
        .unwrap_err()
        .contains("does not follow"));
    first.disconnect();
    stranger.disconnect();
    server.listening.stop();
    shutdown_service(server.service).await;
}
