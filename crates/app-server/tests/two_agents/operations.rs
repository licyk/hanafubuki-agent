use super::*;

#[tokio::test(flavor = "multi_thread")]
async fn user_shell_commands_run_in_the_served_workspace_with_and_without_an_active_turn() {
    use hanafubuki_agent_app_server_protocol::{
        method::METHOD_SESSION_SHELL,
        payload::{FsRootsResult, SessionPromptResult, SessionShellParams, TurnIdentity},
    };
    let server = serve_responses(
        "server-shell",
        vec![(
            hanafubuki_agent::test_support::HOLD.as_bytes().to_vec(),
            Duration::ZERO,
        )],
    )
    .await;
    let client = client(server.address);
    client.connect().await.unwrap();
    let session = client.create_session(None, None).await.unwrap();
    let roots: FsRootsResult =
        serde_json::from_value(client.fs_roots(Some(session)).await.unwrap()).unwrap();
    let cwd = Path::new(&roots.roots[0]).join(format!("server-shell-{}", std::process::id()));
    std::fs::create_dir_all(&cwd).unwrap();
    client
        .set_working_directory(session, &cwd.to_string_lossy())
        .await
        .unwrap();
    let mut events = client.subscribe().unwrap();
    let _: SessionPromptResult = client
        .request(
            METHOD_SESSION_SHELL,
            &SessionShellParams {
                session_id: session,
                command: "echo standalone > standalone.txt".into(),
                turn: None,
            },
        )
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            if let RemoteEvent::SessionEvent { event, .. } = events.recv().await.unwrap() {
                match event["kind"]["type"].as_str() {
                    Some("turn_completed") => break,
                    Some("turn_failed" | "turn_cancelled") => panic!("shell failed: {event}"),
                    _ => {}
                }
            }
        }
    })
    .await
    .unwrap();
    assert!(cwd.join("standalone.txt").is_file());
    let turn = client.prompt(session, "wait").await.unwrap();
    let result: SessionPromptResult = client
        .request(
            METHOD_SESSION_SHELL,
            &SessionShellParams {
                session_id: session,
                command: "echo concurrent > concurrent.txt".into(),
                turn: Some(TurnIdentity {
                    turn_id: turn.turn_id.clone(),
                    generation: turn.generation,
                }),
            },
        )
        .await
        .unwrap();
    assert_eq!(result.turn_id, turn.turn_id);
    assert!(cwd.join("concurrent.txt").is_file());
    client.cancel(session).await.unwrap();
    client.disconnect();
    server.listening.stop();
    shutdown_service(server.service).await;
    std::fs::remove_dir_all(cwd).unwrap();
}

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
async fn switching_providers_uses_the_selected_server_model_and_rejects_stale_writes() {
    use hanafubuki_agent::test_support::{add_test_provider, FakeListing, FakeServer};
    use hanafubuki_agent_app_server_protocol::{method, payload::*};
    let other = FakeServer::with_listings(
        vec![(
            assistant_events("The answer is from the second provider."),
            Duration::ZERO,
        )],
        vec![FakeListing::ok(r#"{"data":[{"id":"fixture-model"}]}"#)],
    )
    .await;
    let server = serve_configured("app-server-model-selection", vec![], |config| {
        add_test_provider(config, "other", "Other", &other.base_url);
    })
    .await;
    let client = client(server.address);
    client.connect().await.unwrap();
    let id = client.create_session(None, None).await.unwrap();
    let catalog: Vec<hanafubuki_agent::AgentProviderModelCatalogResult> = client
        .request(
            method::METHOD_PROVIDERS_MODELS,
            &ProviderModelsParams {
                provider_ids: Some(vec!["other".into()]),
            },
        )
        .await
        .unwrap();
    assert_eq!(catalog.len(), 1);
    assert_eq!(catalog[0].provider_id, "other");
    assert_eq!(catalog[0].models[0].entry.id, "fixture-model");
    let before = &client.resume(id).await.unwrap()["snapshot"];
    let mut params = SessionSetModelParams {
        expected: Some(SessionVersion {
            generation: before["generation"].as_u64().unwrap(),
            revision: before["revision"].as_u64().unwrap(),
        }),
        session_id: id,
        provider_id: "other".into(),
        model: "fixture-model".into(),
    };
    let selected: hanafubuki_agent::AgentSessionRuntimeSnapshot = client
        .request(method::METHOD_SESSION_SET_MODEL, &params)
        .await
        .unwrap();
    assert_eq!(selected.selected_model().provider_id, "other");
    params.provider_id = "provider-1".into();
    assert!(client
        .request::<_, serde_json::Value>(method::METHOD_SESSION_SET_MODEL, &params)
        .await
        .is_err());
    assert!(drive(&client, id, "Which provider?")
        .await
        .contains("The answer is from the second provider."));
    assert_eq!(other.requests.lock().unwrap().len(), 1);
    assert!(server._model.requests.lock().unwrap().is_empty());
    client.disconnect();
    server.listening.stop();
    shutdown_service(server.service).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_client_reads_presets_written_on_the_server() {
    use hanafubuki_agent::{AgentTuiPreferences, AgentTuiPreferencesPatch, AgentTuiPreset};
    use hanafubuki_agent_app_server_protocol::method;
    let server = served("app-server-preferences", &[]).await;
    let first = client(server.address);
    first.connect().await.unwrap();
    let preset = AgentTuiPreset {
        label: Some("Remote preset".into()),
        input: "List my tasks".into(),
    };
    let patch = AgentTuiPreferencesPatch {
        presets: [("1".to_string(), Some(preset.clone()))].into(),
        ..Default::default()
    };
    let saved: AgentTuiPreferences = first
        .request(method::METHOD_TUI_PATCH, &patch)
        .await
        .unwrap();
    assert_eq!(saved.presets.get("1"), Some(&preset));
    first.disconnect();
    let next = client(server.address);
    next.connect().await.unwrap();
    let read: AgentTuiPreferences = next
        .request(method::METHOD_TUI_PREFERENCES, &())
        .await
        .unwrap();
    assert_eq!(read.presets.get("1"), Some(&preset));
    assert_eq!(server.service.tui_preferences().await.unwrap(), read);
    next.disconnect();
    server.listening.stop();
    shutdown_service(server.service).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_client_receives_the_browser_redirect_and_the_server_finishes_oauth() {
    use hanafubuki_agent::test_support::BrowserCallback;
    use hanafubuki_agent::test_support::{oauth_config, start_oauth_fixture};
    use hanafubuki_agent::{
        McpApplicationSnapshot, McpOAuthCallbackRequest, McpOAuthCancelRequest, McpOAuthLogin,
        McpOAuthLoginRequest, McpOAuthPhase, McpServerWriteRequest,
    };
    use hanafubuki_agent_app_server_protocol::method;
    use tokio::io::AsyncWriteExt;
    let (base, fixture) = start_oauth_fixture().await;
    let server = served("app-server-remote-mcp-login", &[]).await;
    let mut config = oauth_config(&base);
    config.enabled = false;
    let id = config.id.clone();
    let revision = server
        .service
        .mcp_snapshot()
        .await
        .unwrap()
        .settings
        .revision;
    server
        .service
        .mcp_write_server(McpServerWriteRequest {
            expected_revision: revision,
            server: config,
        })
        .await
        .unwrap();
    let first = client(server.address);
    first.connect().await.unwrap();
    let callback = BrowserCallback::bind().await.unwrap();
    let start = McpOAuthLoginRequest {
        server_id: id.clone(),
        redirect_uri: callback.redirect_uri(),
    };
    let old: McpOAuthLogin = first
        .request(method::METHOD_MCP_OAUTH_START, &start)
        .await
        .unwrap();
    first.disconnect();
    let next = client(server.address);
    next.connect().await.unwrap();
    let snapshot: McpApplicationSnapshot = next
        .request(method::METHOD_MCP_SNAPSHOT, &())
        .await
        .unwrap();
    assert_eq!(
        snapshot
            .oauth
            .iter()
            .find(|s| s.server_id == id)
            .unwrap()
            .flow_id,
        Some(old.flow_id)
    );
    next.request::<_, ()>(
        method::METHOD_MCP_OAUTH_CANCEL,
        &McpOAuthCancelRequest {
            server_id: id.clone(),
            flow_id: old.flow_id,
        },
    )
    .await
    .unwrap();

    let login: McpOAuthLogin = next
        .request(method::METHOD_MCP_OAUTH_START, &start)
        .await
        .unwrap();
    let query: std::collections::BTreeMap<_, _> = url::Url::parse(&login.authorization_url)
        .unwrap()
        .query_pairs()
        .into_owned()
        .collect();
    assert_eq!(query["redirect_uri"], start.redirect_uri);
    let mut redirect = url::Url::parse(&start.redirect_uri).unwrap();
    redirect
        .query_pairs_mut()
        .append_pair("code", "fixture-code")
        .append_pair("state", &query["state"])
        .append_pair("iss", &base);
    let mut browser = tokio::net::TcpStream::connect(("127.0.0.1", redirect.port().unwrap()))
        .await
        .unwrap();
    browser
        .write_all(
            format!(
                "GET /callback?{} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
                redirect.query().unwrap()
            )
            .as_bytes(),
        )
        .await
        .unwrap();
    let callback_url = callback.wait(std::future::pending()).await.unwrap();
    let complete = McpOAuthCallbackRequest {
        server_id: id.clone(),
        flow_id: login.flow_id,
        callback_url,
    };
    next.request::<_, ()>(method::METHOD_MCP_OAUTH_COMPLETE, &complete)
        .await
        .unwrap();
    assert!(next
        .request::<_, ()>(method::METHOD_MCP_OAUTH_COMPLETE, &complete)
        .await
        .is_err());
    let snapshot = server.service.mcp_snapshot().await.unwrap();
    assert_eq!(
        snapshot
            .oauth
            .iter()
            .find(|s| s.server_id == id)
            .unwrap()
            .phase,
        McpOAuthPhase::Authorized
    );
    next.disconnect();
    server.listening.stop();
    shutdown_service(server.service).await;
    fixture.abort();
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
async fn review_reads_session_branches_and_a_new_controller_can_cancel_it() {
    use hanafubuki_agent::{AgentReviewTarget, AgentReviewTargets};
    use hanafubuki_agent_app_server_protocol::{
        method::METHOD_REVIEW_CANCEL,
        payload::{FsRootsResult, SessionIdParams},
    };
    let server = serve_responses(
        "review-session",
        vec![
            (assistant_events("Ready."), Duration::ZERO),
            (
                hanafubuki_agent::test_support::HOLD.as_bytes().to_vec(),
                Duration::ZERO,
            ),
        ],
    )
    .await;
    let first = client(server.address);
    first.connect().await.unwrap();
    let session = first.create_session(None, None).await.unwrap();
    let roots: FsRootsResult =
        serde_json::from_value(first.fs_roots(Some(session)).await.unwrap()).unwrap();
    let repo = Path::new(&roots.roots[0]).join("review-workspace");
    std::fs::create_dir_all(&repo).unwrap();
    for args in [
        vec!["init", "-b", "peer-review"],
        vec![
            "-c",
            "user.name=Reviewer",
            "-c",
            "user.email=review@example.org",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "--allow-empty",
            "-m",
            "Only on the server",
        ],
    ] {
        assert!(std::process::Command::new("git")
            .args(args)
            .current_dir(&repo)
            .output()
            .unwrap()
            .status
            .success());
    }
    first
        .set_working_directory(session, &repo.to_string_lossy())
        .await
        .unwrap();
    assert_eq!(drive(&first, session, "begin").await, "Ready.");
    let targets: AgentReviewTargets =
        serde_json::from_value(first.review_targets(session).await.unwrap()).unwrap();
    assert_eq!(targets.current_branch.as_deref(), Some("peer-review"));
    assert_eq!(targets.commits[0].subject, "Only on the server");

    let reviewer = first.clone();
    let review = tokio::spawn(async move {
        reviewer
            .review_start(
                session,
                serde_json::to_value(AgentReviewTarget::Custom {
                    instructions: "Inspect the changes".into(),
                })
                .unwrap(),
            )
            .await
    });
    tokio::time::timeout(Duration::from_secs(10), async {
        while server._model.requests().len() < 2 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    tokio::time::timeout(Duration::from_secs(5), first.fs_roots(Some(session)))
        .await
        .unwrap()
        .unwrap();
    let second = client(server.address);
    second.connect().await.unwrap();
    let params = SessionIdParams {
        session_id: session,
    };
    assert!(second
        .request::<_, ()>(METHOD_REVIEW_CANCEL, &params)
        .await
        .is_err());
    second.resume(session).await.unwrap();
    second
        .request::<_, ()>(METHOD_REVIEW_CANCEL, &params)
        .await
        .unwrap();
    assert_eq!(review.await.unwrap().unwrap()["status"], "cancelled");
    first.disconnect();
    second.disconnect();
    server.listening.stop();
    shutdown_service(server.service).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn terminal_management_survives_disconnect_and_respects_session_ownership() {
    use hanafubuki_agent::{AgentBackgroundTerminalSnapshot, AgentBackgroundTerminalStopOutcome};
    use hanafubuki_agent_app_server_protocol::{
        method::{METHOD_BACKGROUND_STOP_TERMINALS, METHOD_BACKGROUND_TERMINALS},
        payload::SessionIdParams,
    };
    let command = if cfg!(windows) {
        "Start-Sleep -Seconds 60"
    } else {
        "sleep 60"
    };
    let args = serde_json::json!({"cmd":command, "login":false, "yield_time_ms":100});
    let server = serve_responses(
        "terminal-management",
        vec![
            (
                hanafubuki_agent::test_support::tool_events("exec_command", &args.to_string()),
                Duration::ZERO,
            ),
            (assistant_events("The process is running."), Duration::ZERO),
            (assistant_events("Stopped."), Duration::ZERO),
        ],
    )
    .await;
    let first = client(server.address);
    first.connect().await.unwrap();
    let session = first.create_session(None, None).await.unwrap();
    first
        .set_session_permission_mode(session, "full_access")
        .await
        .unwrap();
    first
        .set_session_sandbox_mode(session, "full-access")
        .await
        .unwrap();
    assert_eq!(
        drive(&first, session, "Start the process").await,
        "The process is running."
    );
    first.disconnect();

    let second = client(server.address);
    second.connect().await.unwrap();
    let other = SessionIdParams {
        session_id: second.create_session(None, None).await.unwrap(),
    };
    let params = SessionIdParams {
        session_id: session,
    };
    assert!(second
        .request::<_, AgentBackgroundTerminalStopOutcome>(METHOD_BACKGROUND_STOP_TERMINALS, &params)
        .await
        .is_err());
    let empty: Vec<AgentBackgroundTerminalSnapshot> = second
        .request(METHOD_BACKGROUND_TERMINALS, &other)
        .await
        .unwrap();
    assert!(empty.is_empty());
    second.resume(session).await.unwrap();
    let running: Vec<AgentBackgroundTerminalSnapshot> = second
        .request(METHOD_BACKGROUND_TERMINALS, &params)
        .await
        .unwrap();
    assert_eq!(running.len(), 1);
    assert_eq!(running[0].command, command);
    let outcome: AgentBackgroundTerminalStopOutcome = second
        .request(METHOD_BACKGROUND_STOP_TERMINALS, &params)
        .await
        .unwrap();
    assert!(outcome.retained.is_empty());
    assert_eq!(outcome.disposed[0].execution_id, running[0].execution_id);
    let remaining: Vec<AgentBackgroundTerminalSnapshot> = second
        .request(METHOD_BACKGROUND_TERMINALS, &params)
        .await
        .unwrap();
    assert!(remaining.is_empty());
    second.disconnect();
    server.listening.stop();
    shutdown_service(server.service).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn task_details_and_controls_follow_the_parent_session_tree() {
    use hanafubuki_agent::{AgentSubagentState, AgentTaskAction, AgentTaskView};
    use hanafubuki_agent_app_server_protocol::{
        method::{METHOD_BACKGROUND_CONTROL, METHOD_BACKGROUND_TASK_VIEW},
        payload::{BackgroundControlParams, SessionIdParams},
    };
    let task = "Count the files and report the total.";
    let assignment =
        serde_json::json!({"task_name":"counter","message":task,"fork_turns":"none"}).to_string();
    let server = serve_responses(
        "task-manager",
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
            (assistant_events("Closed."), Duration::ZERO),
        ],
    )
    .await;
    let first = client(server.address);
    first.connect().await.unwrap();
    let root = first.create_session(None, None).await.unwrap();
    drive(&first, root, "Delegate the file count.").await;
    first.disconnect();
    let controller = client(server.address);
    controller.connect().await.unwrap();
    controller.resume(root).await.unwrap();
    let params = SessionIdParams { session_id: root };
    let view: AgentTaskView = controller
        .request(METHOD_BACKGROUND_TASK_VIEW, &params)
        .await
        .unwrap();
    let child = &view.tasks.agents[0];
    assert_eq!(child.parent_session_id.value(), root);
    assert_eq!(view.details[&child.session_id].task, task);
    assert_eq!(view.details[&child.session_id].work.agents, 0);
    let mut close = BackgroundControlParams {
        session_id: controller.create_session(None, None).await.unwrap(),
        action: AgentTaskAction::CloseAgent {
            session_id: child.session_id,
        },
    };
    assert!(controller
        .request::<_, ()>(METHOD_BACKGROUND_CONTROL, &close)
        .await
        .unwrap_err()
        .contains("another conversation"));
    close.session_id = root;
    controller
        .request::<_, ()>(METHOD_BACKGROUND_CONTROL, &close)
        .await
        .unwrap();
    let view: AgentTaskView = controller
        .request(METHOD_BACKGROUND_TASK_VIEW, &params)
        .await
        .unwrap();
    assert_eq!(view.tasks.agents[0].status, AgentSubagentState::Closed);
    controller.disconnect();
    server.listening.stop();
    shutdown_service(server.service).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn git_diff_uses_the_current_workspace_of_each_served_session() {
    use hanafubuki_agent_app_server_protocol::{
        method::METHOD_FS_DIFF,
        payload::{FsRootsParams, FsRootsResult},
    };
    let server = served("session-diff", &[]).await;
    let client = client(server.address);
    client.connect().await.unwrap();
    let first = client.create_session(None, None).await.unwrap();
    let second = client.create_session(None, None).await.unwrap();
    let roots: FsRootsResult =
        serde_json::from_value(client.fs_roots(Some(first)).await.unwrap()).unwrap();
    let params = |session| FsRootsParams {
        session_id: Some(session),
    };
    for (session, name) in [(first, "first-repository"), (second, "second-repository")] {
        let dir = Path::new(&roots.roots[0]).join(name);
        std::fs::create_dir_all(&dir).unwrap();
        assert!(std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(&dir)
            .status()
            .unwrap()
            .success());
        std::fs::write(dir.join("new file.txt"), format!("{name}\n")).unwrap();
        client
            .set_working_directory(session, &dir.to_string_lossy())
            .await
            .unwrap();
    }
    for (session, expected, other) in [
        (first, "first-repository", "second-repository"),
        (second, "second-repository", "first-repository"),
    ] {
        let patch = client
            .request::<_, Option<String>>(METHOD_FS_DIFF, &params(session))
            .await
            .unwrap()
            .unwrap();
        assert!(patch.contains(&format!("+{expected}")), "{patch}");
        assert!(!patch.contains(other));
    }
    client.disconnect();
    server.listening.stop();
    shutdown_service(server.service).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn worktrees_use_the_session_repository_and_keep_the_original_workspace() {
    use hanafubuki_agent::AgentWorktree;
    use hanafubuki_agent_app_server_protocol::{
        method,
        payload::{FsRootsParams, FsRootsResult, WorktreeCreateParams, WorktreeRemoveParams},
    };
    let server = served("server-worktrees", &[]).await;
    let client = client(server.address);
    client.connect().await.unwrap();
    let id = client.create_session(None, None).await.unwrap();
    let session = FsRootsParams {
        session_id: Some(id),
    };
    let roots: FsRootsResult =
        serde_json::from_value(client.fs_roots(Some(id)).await.unwrap()).unwrap();
    let repo = Path::new(&roots.roots[0]).join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    for args in [
        vec!["init", "-q", "-b", "main"],
        vec![
            "-c",
            "user.name=Reviewer",
            "-c",
            "user.email=review@example.org",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "--allow-empty",
            "-m",
            "Server commit",
        ],
    ] {
        assert!(std::process::Command::new("git")
            .args(args)
            .current_dir(&repo)
            .output()
            .unwrap()
            .status
            .success());
    }
    client
        .set_working_directory(id, &repo.to_string_lossy())
        .await
        .unwrap();
    assert!(client
        .request::<_, Option<String>>(method::METHOD_WORKTREE_AVAILABILITY, &session)
        .await
        .unwrap()
        .is_none());
    let created: AgentWorktree = client
        .request(
            method::METHOD_WORKTREE_CREATE,
            &WorktreeCreateParams {
                source_session_id: Some(id),
                session_id: None,
            },
        )
        .await
        .unwrap();
    assert!(created.owner.is_none());
    let fork = client.create_session(None, None).await.unwrap();
    client
        .worktree_bind(fork, &created.path.to_string_lossy())
        .await
        .unwrap();
    client
        .set_working_directory(fork, &created.path.to_string_lossy())
        .await
        .unwrap();
    let listed: Vec<AgentWorktree> = client
        .request(method::METHOD_WORKTREE_LIST, &session)
        .await
        .unwrap();
    assert_eq!(listed[0].owner.unwrap().value(), fork);
    let mut remove = WorktreeRemoveParams {
        session_id: Some(fork),
        path: created.path.to_string_lossy().into_owned(),
    };
    assert!(client
        .request::<_, ()>(method::METHOD_WORKTREE_REMOVE, &remove)
        .await
        .is_err());
    client
        .set_working_directory(fork, &repo.to_string_lossy())
        .await
        .unwrap();
    remove.session_id = Some(id);
    client
        .request::<_, ()>(method::METHOD_WORKTREE_REMOVE, &remove)
        .await
        .unwrap();
    assert!(!created.path.exists());
    let after: FsRootsResult =
        serde_json::from_value(client.fs_roots(Some(id)).await.unwrap()).unwrap();
    assert!(Path::new(&after.roots[0]).ends_with("repo"));
    client.disconnect();
    server.listening.stop();
    shutdown_service(server.service).await;
}
