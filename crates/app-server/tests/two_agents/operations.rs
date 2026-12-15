use super::*;

#[tokio::test(flavor = "multi_thread")]
async fn user_shell_commands_run_in_the_served_workspace_with_and_without_an_active_turn() {
    use hanafubuki_agent_app_server_protocol::{
        method::METHOD_SESSION_SHELL,
        payload::{
            FsRootsResult, SessionPromptResult, SessionShellParams, SessionShellResult,
            TurnIdentity,
        },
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
                operation_id: None,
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
    let operation = |id: &str| SessionShellParams {
        session_id: session,
        operation_id: Some(id.to_owned()),
        command: "echo concurrent >> concurrent.txt".into(),
        turn: Some(TurnIdentity {
            turn_id: turn.turn_id.clone(),
            generation: turn.generation,
        }),
    };
    let first = operation("62aa3a2f-8a62-4bb7-b2c1-88b94ac9fa09");
    let second = operation("f4f2210f-1e97-49ea-821d-c01ec2d3d073");
    let run = |params| client.request::<_, SessionShellResult>(METHOD_SESSION_SHELL, params);
    let (one, two) = tokio::try_join!(run(&first), run(&second)).unwrap();
    for (receipt, request) in [(&one, &first), (&two, &second)] {
        assert_eq!(receipt.turn.turn_id, turn.turn_id);
        assert_eq!(
            receipt.call_id.as_deref(),
            Some(format!("user-shell-{}", request.operation_id.as_ref().unwrap()).as_str())
        );
    }
    assert!(run(&first)
        .await
        .unwrap_err()
        .contains("already been submitted"));
    assert!(one.call_id != two.call_id);
    assert!(cwd.join("concurrent.txt").is_file());
    client.cancel(session).await.unwrap();
    client.disconnect();
    server.listening.stop();
    shutdown_service(server.service).await;
    std::fs::remove_dir_all(cwd).unwrap();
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
async fn terminal_management_survives_disconnect_and_respects_session_ownership() {
    use hanafubuki_agent::{
        AgentBackgroundTerminalSnapshot, AgentBackgroundTerminalStopOutcome, AgentExecutionOutput,
        AgentTaskView,
    };
    use hanafubuki_agent_app_server_protocol::{
        method::{
            METHOD_BACKGROUND_STOP_TERMINALS, METHOD_BACKGROUND_TASK_VIEW,
            METHOD_BACKGROUND_TERMINALS, METHOD_BACKGROUND_TERMINAL_OUTPUT,
        },
        payload::{SessionIdParams, TerminalOutputParams},
    };
    let command = if cfg!(windows) {
        "1..7 | ForEach-Object { Write-Output \"line-$_\" }; Start-Sleep -Seconds 60"
    } else {
        "for i in 1 2 3 4 5 6 7; do echo line-$i; done; sleep 60"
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
    let view: AgentTaskView = first
        .request(
            METHOD_BACKGROUND_TASK_VIEW,
            &SessionIdParams {
                session_id: session,
            },
        )
        .await
        .unwrap();
    let target = view.tasks.terminals[0].target();
    let read = TerminalOutputParams {
        session_id: session,
        target,
        offset: 0,
    };
    let output = tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let page: AgentExecutionOutput = first
                .request(METHOD_BACKGROUND_TERMINAL_OUTPUT, &read)
                .await
                .unwrap();
            if page
                .chunks
                .iter()
                .any(|chunk| chunk.text.contains("line-7") && chunk.text.ends_with('\n'))
            {
                break page;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap();
    assert!(output
        .chunks
        .iter()
        .any(|chunk| chunk.text.contains("line-1")));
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
        .request::<_, AgentExecutionOutput>(METHOD_BACKGROUND_TERMINAL_OUTPUT, &read)
        .await
        .is_err());
    let foreign = TerminalOutputParams {
        session_id: other.session_id,
        ..read.clone()
    };
    assert!(second
        .request::<_, AgentExecutionOutput>(METHOD_BACKGROUND_TERMINAL_OUTPUT, &foreign)
        .await
        .is_err());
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
    assert_eq!(running[0].recent_output.len(), 3);
    let replay: AgentExecutionOutput = second
        .request(METHOD_BACKGROUND_TERMINAL_OUTPUT, &read)
        .await
        .unwrap();
    assert_eq!(replay.start_offset, 0);
    assert_eq!(replay.chunks, output.chunks);
    let mut stale = serde_json::to_value(&read).unwrap();
    stale["target"]["generation"] = serde_json::json!(target.generation.value() + 1);
    assert!(second
        .request::<_, AgentExecutionOutput>(METHOD_BACKGROUND_TERMINAL_OUTPUT, &stale)
        .await
        .is_err());
    use hanafubuki_agent_app_server_protocol::method::{
        METHOD_BACKGROUND_CONTROL, METHOD_DAEMON_FORCE_SHUTDOWN,
    };
    assert!(second
        .request::<_, serde_json::Value>(METHOD_DAEMON_FORCE_SHUTDOWN, &serde_json::json!({}))
        .await
        .is_err());
    assert!(!server.shutdown.is_forced());
    server.shutdown.notify();
    let next = TerminalOutputParams {
        offset: replay.next_offset,
        ..read.clone()
    };
    let empty: AgentExecutionOutput = second
        .request(METHOD_BACKGROUND_TERMINAL_OUTPUT, &next)
        .await
        .unwrap();
    assert!(empty.chunks.is_empty());
    assert_eq!(empty.start_offset, replay.next_offset);
    let resume = serde_json::json!({"sessionId":session,"action":{"type":"resume"}});
    assert!(second
        .request::<_, serde_json::Value>(METHOD_BACKGROUND_CONTROL, &resume)
        .await
        .unwrap_err()
        .contains("draining"));
    let outcome: AgentBackgroundTerminalStopOutcome = second
        .request(METHOD_BACKGROUND_STOP_TERMINALS, &params)
        .await
        .unwrap();
    assert!(outcome.retained.is_empty());
    assert_eq!(outcome.disposed[0].execution_id, running[0].execution_id);
    let disposed: Option<AgentExecutionOutput> = second
        .request(METHOD_BACKGROUND_TERMINAL_OUTPUT, &read)
        .await
        .unwrap();
    assert!(disposed.is_none());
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
async fn remote_tasks_include_a_side_terminal_and_enforce_its_ownership() {
    use hanafubuki_agent::{
        AgentExecutionOutput, AgentSessionRuntimeSnapshot, AgentTaskAction, AgentTaskView,
    };
    use hanafubuki_agent_app_server_protocol::{
        method,
        payload::{
            BackgroundControlParams, SessionIdParams, SideCreateParams, TerminalOutputParams,
        },
    };
    let command = if cfg!(windows) {
        "Write-Output remote-side; Start-Sleep -Seconds 60"
    } else {
        "echo remote-side; sleep 60"
    };
    let args = serde_json::json!({"cmd":command,"yield_time_ms":500}).to_string();
    let server = serve_responses(
        "task-side",
        vec![
            (assistant_events("Ready."), Duration::ZERO),
            (
                hanafubuki_agent::test_support::tool_events("exec_command", &args),
                Duration::ZERO,
            ),
            (assistant_events("Running."), Duration::ZERO),
            (assistant_events("Stopped."), Duration::ZERO),
        ],
    )
    .await;
    let client = client(server.address);
    client.connect().await.unwrap();
    let root = client.create_session(None, None).await.unwrap();
    drive(&client, root, "Parent").await;
    let side: AgentSessionRuntimeSnapshot = client
        .request(
            method::METHOD_SIDE_CREATE,
            &SideCreateParams {
                session_id: root,
                saved: false,
            },
        )
        .await
        .unwrap();
    let id = side.id.value();
    client
        .set_session_permission_mode(id, "full_access")
        .await
        .unwrap();
    client
        .set_session_sandbox_mode(id, "full-access")
        .await
        .unwrap();
    assert_eq!(drive(&client, id, "Start the task").await, "Running.");
    let foreign = client.create_session(None, None).await.unwrap();
    let view = async |session_id| -> AgentTaskView {
        client
            .request(
                method::METHOD_BACKGROUND_TASK_VIEW,
                &SessionIdParams { session_id },
            )
            .await
            .unwrap()
    };
    let tasks = view(root).await.tasks;
    assert_eq!(tasks.terminals.len(), 1);
    let target = tasks.terminals[0].target();
    assert_eq!(target.owner, side.id);
    assert_eq!(view(id).await.tasks.terminals[0].target(), target);
    assert!(view(foreign).await.tasks.terminals.is_empty());
    let read = async |session_id| {
        client
            .request::<_, AgentExecutionOutput>(
                method::METHOD_BACKGROUND_TERMINAL_OUTPUT,
                &TerminalOutputParams {
                    session_id,
                    target,
                    offset: 0,
                },
            )
            .await
    };
    assert!(read(foreign).await.is_err());
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            if read(root)
                .await
                .unwrap()
                .chunks
                .iter()
                .any(|chunk| chunk.text.contains("remote-side"))
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap();
    let stop = async |session_id| {
        client
            .request::<_, ()>(
                method::METHOD_BACKGROUND_CONTROL,
                &BackgroundControlParams {
                    session_id,
                    action: AgentTaskAction::CloseRootTerminals {
                        targets: vec![target],
                    },
                },
            )
            .await
    };
    assert!(stop(foreign).await.is_err());
    stop(root).await.unwrap();
    assert!(view(id).await.tasks.terminals.is_empty());
    client.disconnect();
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
    server.shutdown.notify();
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
async fn anonymous_connections_cannot_administer_the_instance() {
    use hanafubuki_agent_app_server_protocol::method::*;
    let server = served("anonymous-management", &[]).await;
    let service = Arc::new(server.service.clone());
    let listener = listen(
        WebSocketOptions::new(
            ([127, 0, 0, 1], 0).into(),
            hanafubuki_agent_websocket_auth::WebsocketAuthPolicy::none(),
        ),
        move |carrier| {
            let service = service.clone();
            async move {
                AppServer::new(
                    service,
                    AppServerOptions {
                        server: ServerInfo {
                            name: "anonymous".into(),
                            version: "1".into(),
                        },
                    },
                )
                .serve(carrier)
                .await
            }
        },
    )
    .await
    .unwrap();
    let anonymous = client(listener.address);
    anonymous.connect().await.unwrap();
    let session = anonymous.create_session(None, None).await.unwrap();
    let page: hanafubuki_agent::trajectory::TrajectoryPage = anonymous
        .request(
            METHOD_SESSION_TRAJECTORY_PAGE,
            &hanafubuki_agent::trajectory::TrajectoryPageRequest::latest(
                hanafubuki_agent::AgentSessionId::new(session),
                10,
            ),
        )
        .await
        .unwrap();
    assert!(page.recording);
    for method in [
        METHOD_SHUTDOWN,
        METHOD_SETTINGS_ACTION,
        METHOD_SETTINGS_SECRET,
        METHOD_MAINTENANCE,
        METHOD_EXTENSIONS_INVOKE,
        METHOD_EXTENSIONS_LIST,
        METHOD_SETTINGS_VIEW,
        METHOD_PROVIDERS_REGISTRY,
        METHOD_PACKAGES_GRANT_PERMISSIONS,
        METHOD_MCP_OAUTH_START,
        METHOD_MCP_SNAPSHOT,
    ] {
        let result: Result<serde_json::Value, _> = anonymous
            .request(method, &serde_json::json!({"management":true}))
            .await;
        assert!(
            result.unwrap_err().contains("authenticated management"),
            "{method}"
        );
    }
    let owner = client(server.address);
    owner.connect().await.unwrap();
    let _: serde_json::Value = owner.request(METHOD_PROVIDERS_REGISTRY, &()).await.unwrap();
    anonymous.stop();
    owner.stop();
    listener.stop();
    server.listening.stop();
    shutdown_service(server.service).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn registry_and_runtime_preferences_expose_only_client_fields() {
    use hanafubuki_agent_app_server_protocol::method::{
        METHOD_PROVIDERS_REGISTRY, METHOD_SETTINGS_VIEW,
    };
    let server = serve_configured("redacted-provider", vec![], |config| {
        config
            .mutate_providers(1, |r| {
                r.providers[0].api_token = Some("provider-test-credential".into());
                r.providers[0].request_headers.push(
                    hanafubuki_agent::AgentProviderHeaderSettings {
                        name: "X-Custom".into(),
                        value: "private-header-content".into(),
                    },
                );
                Ok(())
            })
            .unwrap();
    })
    .await;
    let client = client(server.address);
    client.connect().await.unwrap();
    let registry: serde_json::Value = client
        .request(METHOD_PROVIDERS_REGISTRY, &())
        .await
        .unwrap();
    let row = &registry["providers"][0];
    assert_eq!(row["tokenConfigured"], true);
    assert_eq!(row["requestHeaderNames"][0], "X-Custom");
    assert!(row.get("apiToken").is_none() && row.get("requestHeaders").is_none());
    assert!(!registry.to_string().contains("private-header-content"));
    let settings: serde_json::Value = client.request(METHOD_SETTINGS_VIEW, &()).await.unwrap();
    assert!(settings.get("permissionMode").is_some() && settings.get("settings").is_none());
    use hanafubuki_agent_app_server_protocol::method::{
        METHOD_SETTINGS_ACTION, METHOD_SETTINGS_CATALOG, METHOD_SETTINGS_SECRET,
    };
    let catalog: serde_json::Value = client.request(METHOD_SETTINGS_CATALOG, &()).await.unwrap();
    assert!(!catalog.to_string().contains("provider-test-credential"));
    let providers = catalog["collections"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == "providers")
        .unwrap();
    assert_eq!(providers["records"][0]["secretsSet"][0], "apiToken");
    let field = serde_json::json!({"group":"providers","record":"provider-1","key":"apiToken"});
    let initial_revision = providers["revision"].as_u64().unwrap();
    for (revision, (changes, expected)) in (initial_revision..).zip([
        (
            serde_json::json!({"displayName":"Renamed"}),
            Some("provider-test-credential"),
        ),
        (
            serde_json::json!({"apiToken":"replacement-for-test"}),
            Some("replacement-for-test"),
        ),
        (serde_json::json!({"apiToken":null}), None),
    ]) {
        let _:serde_json::Value=client.request(METHOD_SETTINGS_ACTION,&serde_json::json!({"collection":"providers","record":"provider-1","action":"save","expectedRevision":revision,"values":changes})).await.unwrap();
        let read: Option<String> = client
            .request(METHOD_SETTINGS_SECRET, &field)
            .await
            .unwrap();
        assert_eq!(read.as_deref(), expected);
    }
    let nonsecret: Result<serde_json::Value, _> = client
        .request(
            METHOD_SETTINGS_SECRET,
            &serde_json::json!({"group":"providers","record":"provider-1","key":"displayName"}),
        )
        .await;
    assert!(nonsecret.unwrap_err().contains("unknown secret field"));
    client.stop();
    server.listening.stop();
    shutdown_service(server.service).await;
}
