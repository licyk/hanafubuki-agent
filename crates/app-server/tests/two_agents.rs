//! The second and third acceptance criteria over a real WebSocket: one Agent
//! serves, a `remote` client of another drives it, and two such connections
//! never see each other's sessions.
//!
//! The two "machines" are two Agents in one process here, which is what the
//! criteria are about: the protocol is symmetric, so what works across a
//! network works across two instances. The SSH forward the deployment uses is
//! checked by `plugin-remote`'s own tunnel suite.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use hanafubuki_agent::test_support::{
    assistant_events, configure_test_provider, reopen_service, shutdown_service, test_host,
    test_paths,
};
use hanafubuki_agent_app_server::transport::websocket::{listen, WebSocketOptions};
use hanafubuki_agent_app_server::{AppServer, AppServerOptions};
use hanafubuki_agent_app_server_protocol::payload::ServerInfo;
use hanafubuki_agent_plugin_remote::{
    DismissAll, RejectAll, RemoteAgentService, RemoteConfig, RemoteEvent,
};

/// A served Agent: what listens, and the Agents behind it.
struct Served {
    address: std::net::SocketAddr,
    listening: hanafubuki_agent_app_server::transport::websocket::Listening,
    service: hanafubuki_agent::AgentApplicationService,
    /// Held for as long as the Agent that answers through it runs: dropping
    /// it stops the model the turn asks.
    _model: hanafubuki_agent::test_support::FakeServer,
}

/// An Agent that answers `answers` turns and then serves them over loopback.
async fn served(name: &str, answers: &[&str]) -> Served {
    let responses = answers
        .iter()
        .map(|text| (assistant_events(text), Duration::ZERO))
        .collect();
    serve_responses(name, responses).await
}

async fn serve_responses(name: &str, responses: Vec<(Vec<u8>, Duration)>) -> Served {
    serve_configured(name, responses, |_| {}).await
}

async fn serve_configured(
    name: &str,
    responses: Vec<(Vec<u8>, Duration)>,
    configure: impl FnOnce(&hanafubuki_agent::AgentConfig),
) -> Served {
    let model = hanafubuki_agent::test_support::FakeServer::start(responses).await;
    let paths = test_paths(name);
    let config = hanafubuki_agent::AgentConfig::layered(&paths.config_dir, Default::default());
    configure_test_provider(&config, &model.base_url, None);
    configure(&config);
    config.set_plugin_disabled("titles", true).unwrap();
    config.set_plugin_disabled("remote", true).unwrap();
    let service = reopen_service(config, test_host(&paths), &paths);
    service.start_plugins().await;
    let serving = Arc::new(service.clone());
    let routes = Arc::new(hanafubuki_agent_app_server::Routes::new());
    let next = std::sync::atomic::AtomicU64::new(1);
    let listening = listen(
        WebSocketOptions::new(
            ([127, 0, 0, 1], 0).into(),
            hanafubuki_agent_websocket_auth::WebsocketAuthPolicy::capability_token("token"),
        ),
        move |carrier| {
            let serving = serving.clone();
            let routes = routes.clone();
            let connection = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            async move {
                let mut server = AppServer::over(
                    serving,
                    AppServerOptions {
                        server: ServerInfo {
                            name: "hanafubuki-agent".to_string(),
                            version: "0".to_string(),
                        },
                    },
                    routes,
                    connection,
                );
                server.serve(carrier).await
            }
        },
    )
    .await
    .expect("the port is bound");
    let address = listening.address;
    Served {
        address,
        listening,
        service,
        _model: model,
    }
}

/// A `remote` client pointed at `address`.
fn client(address: std::net::SocketAddr) -> RemoteAgentService {
    client_with_questions(address, Arc::new(DismissAll))
}

fn client_with_questions(
    address: std::net::SocketAddr,
    questions: Arc<dyn hanafubuki_agent_plugin_remote::QuestionAnswerer>,
) -> RemoteAgentService {
    RemoteAgentService::new(
        RemoteConfig {
            url: format!("ws://{address}"),
            token: Some("token".to_string()),
            provider: "fixture".to_string(),
            model: "fixture-model".to_string(),
            request_timeout_seconds: 30,
            ..RemoteConfig::default()
        },
        Arc::new(RejectAll),
        questions,
        hanafubuki_agent_contracts::CancellationToken::default(),
    )
}

#[tokio::test(flavor = "multi_thread")]
async fn a_fresh_client_can_resume_and_prompt_after_the_first_disconnects() {
    let server = served(
        "app-server-detached",
        &["The answer is A.", "The answer is B."],
    )
    .await;
    let first = client(server.address);
    first.connect().await.unwrap();
    let session = first.create_session(None, None).await.unwrap();
    assert!(drive(&first, session, "first")
        .await
        .contains("The answer is A."));
    first.disconnect();
    drop(first);

    let second = client(server.address);
    second.connect().await.unwrap();
    let resumed = second.resume(session).await.unwrap();
    assert_eq!(resumed["snapshot"]["id"], session);
    assert!(drive(&second, session, "second")
        .await
        .contains("The answer is B."));
    second.disconnect();
    server.listening.stop();
    shutdown_service(server.service).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_controller_can_steer_and_cancel_the_original_running_turn() {
    let mut held = hanafubuki_agent::test_support::HOLD.as_bytes().to_vec();
    held.extend(assistant_events("held"));
    let server = serve_responses("app-server-takeover", vec![(held, Duration::ZERO)]).await;
    let first = client(server.address);
    let second = client(server.address);
    first.connect().await.unwrap();
    let session = first.create_session(None, None).await.unwrap();
    let receipt = first.prompt(session, "wait").await.unwrap();
    assert!(server.service.has_active_work());
    second.connect().await.unwrap();
    let resumed = second.resume(session).await.unwrap();
    assert_eq!(
        resumed["snapshot"]["turn"]["id"].to_string(),
        receipt.turn_id
    );
    assert_eq!(
        resumed["snapshot"]["turn"]["generation"],
        receipt.generation
    );
    assert!(first
        .cancel(session)
        .await
        .unwrap_err()
        .contains("does not drive"));
    first.disconnect();
    let turn = hanafubuki_agent_app_server_protocol::payload::TurnIdentity {
        turn_id: receipt.turn_id,
        generation: receipt.generation,
    };
    let stale = hanafubuki_agent_app_server_protocol::payload::TurnIdentity {
        generation: turn.generation + 1,
        ..turn.clone()
    };
    assert!(second.cancel_turn(session, Some(stale)).await.is_err());
    second
        .steer_turn(session, "continue", Some(turn.clone()))
        .await
        .unwrap();
    second.cancel_turn(session, Some(turn)).await.unwrap();
    assert!(server
        .service
        .snapshot(hanafubuki_agent::AgentSessionId::new(session))
        .unwrap()
        .turn
        .unwrap()
        .phase
        .is_terminal());
    second.disconnect();
    server.listening.stop();
    shutdown_service(server.service).await;
}

struct AnswerOnConnection {
    asked: tokio::sync::mpsc::UnboundedSender<String>,
    release: Arc<tokio::sync::Notify>,
}

impl hanafubuki_agent_plugin_remote::QuestionAnswerer for AnswerOnConnection {
    fn answer<'a>(
        &'a self,
        request: &'a hanafubuki_agent_plugin_remote::QuestionRequest,
    ) -> hanafubuki_agent_plugin_remote::AnswerFuture<'a> {
        Box::pin(async move {
            self.asked.send(request.request_id.clone()).unwrap();
            self.release.notified().await;
            hanafubuki_agent_plugin_remote::QuestionOutcome::Answered(
                serde_json::json!([{"questionId":"branch","optionId":"main"}]),
            )
        })
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_new_connection_can_answer_the_question_left_open_on_the_server() {
    let options = serde_json::json!({"questions":[{"id":"branch","header":"Branch","question":"Which branch?", "options":[
        {"id":"main","label":"Main","description":""},{"id":"next","label":"Next","description":""}
    ]}]});
    let server = serve_responses(
        "app-server-pending-input",
        vec![
            (
                hanafubuki_agent::test_support::tool_events(
                    "request_user_input",
                    &options.to_string(),
                ),
                Duration::ZERO,
            ),
            (assistant_events("Answered."), Duration::ZERO),
        ],
    )
    .await;
    let (asked, mut received) = tokio::sync::mpsc::unbounded_channel();
    let new_client = || {
        let release = Arc::new(tokio::sync::Notify::new());
        (
            client_with_questions(
                server.address,
                Arc::new(AnswerOnConnection {
                    asked: asked.clone(),
                    release: release.clone(),
                }),
            ),
            release,
        )
    };
    let (first, old_answer) = new_client();
    first.connect().await.unwrap();
    let session = first.create_session(None, None).await.unwrap();
    first.prompt(session, "ask me").await.unwrap();
    let timeout = Duration::from_secs(15);
    let pending = tokio::time::timeout(timeout, received.recv())
        .await
        .unwrap()
        .unwrap();
    first.disconnect();
    let (second, answer) = new_client();
    second.connect().await.unwrap();
    let mut events = second.subscribe().unwrap();
    second.resume(session).await.unwrap();
    assert_eq!(
        tokio::time::timeout(timeout, received.recv())
            .await
            .unwrap()
            .unwrap(),
        pending
    );
    old_answer.notify_one();
    answer.notify_one();
    tokio::time::timeout(timeout, async {
        let mut answered = false;
        loop {
            if let RemoteEvent::SessionEvent { event, .. } = events.recv().await.unwrap() {
                match event["kind"]["type"].as_str() {
                    Some("user_input_resolved") => {
                        let result = &event["kind"]["resolution"]["answers"][0];
                        assert_eq!(result["questionId"], "branch");
                        answered = true;
                    }
                    Some("turn_completed") => {
                        assert!(answered);
                        break;
                    }
                    Some("turn_failed" | "turn_cancelled") => panic!("turn ended: {event}"),
                    _ => {}
                }
            }
        }
    })
    .await
    .unwrap();
    second.disconnect();
    server.listening.stop();
    shutdown_service(server.service).await;
}

/// Drives one turn through `client` and returns the answer it reported.
async fn drive(client: &RemoteAgentService, session_id: u64, text: &str) -> String {
    let mut events = client.subscribe().expect("a subscription");
    client
        .prompt(session_id, text)
        .await
        .expect("the prompt is queued");
    let mut answer = String::new();
    loop {
        let event = tokio::time::timeout(Duration::from_secs(60), events.recv())
            .await
            .expect("the turn reports its events")
            .expect("the stream is open");
        let RemoteEvent::SessionEvent {
            session_id: from,
            event,
        } = event
        else {
            continue;
        };
        if from != session_id.to_string() {
            continue;
        }
        let text = event.to_string();
        if let Some(index) = text.find("The answer") {
            answer.push_str(&text[index..]);
        }
        match event["kind"]["type"].as_str().unwrap_or_default() {
            "turn_completed" => return answer,
            "turn_failed" | "turn_cancelled" => panic!("the turn ended: {event}"),
            _ => {}
        }
    }
}

/// `/cd` against a peer moves that session's workspace on the peer, and the
/// roots the client reads back are the peer's paths — not this machine's.
#[tokio::test(flavor = "multi_thread")]
async fn changing_the_directory_of_a_peer_session_moves_it_there() {
    let server = served("app-server-workspace", &["The answer is 3."]).await;
    let driving = client(server.address);
    driving.connect().await.expect("the server is reached");
    let session = driving
        .create_session(None, None)
        .await
        .expect("a session on the peer");
    let before = driving
        .fs_roots(Some(session))
        .await
        .expect("the peer's roots are readable");

    // A directory that exists on the peer, made beside a root the peer has
    // already resolved. A path of this process's own — `temp_dir()` — would
    // read back differently: the peer resolves what it adopts, so macOS turns
    // `/var/...` into `/private/var/...` and Windows drops the verbatim
    // prefix. Building the name under a resolved root keeps this assertion
    // about the move rather than about that difference.
    let before_roots: hanafubuki_agent_app_server_protocol::payload::FsRootsResult =
        serde_json::from_value(before.clone()).expect("a roots answer");
    let beside = before_roots.roots.first().expect("the peer has a root");
    let target = Path::new(beside).join(format!(
        "hanafubuki-peer-cd-{}-{}",
        std::process::id(),
        session
    ));
    std::fs::create_dir_all(&target).unwrap();
    driving
        .set_working_directory(session, &target.to_string_lossy())
        .await
        .expect("the peer's session moves");

    // Read back from the peer rather than assumed.
    let after = driving
        .fs_roots(Some(session))
        .await
        .expect("the peer's roots are readable");
    assert_ne!(
        before, after,
        "the peer's workspace moved: {before:?} -> {after:?}"
    );
    let roots: hanafubuki_agent_app_server_protocol::payload::FsRootsResult =
        serde_json::from_value(after).expect("a roots answer");
    let reported = roots.roots.first().expect("a root came back");
    assert_eq!(reported.as_str(), target.to_string_lossy(), "{roots:?}");
    let _ = std::fs::remove_dir_all(&target);

    driving.shutdown().await.ok();
    server.listening.stop();
    shutdown_service(server.service).await;
}

/// One Agent drives another: the session is created on the server, the turn
/// runs on the server's model, and its events arrive at the client.
#[tokio::test(flavor = "multi_thread")]
async fn one_agent_drives_another_over_websocket() {
    let server = served("app-server-driven", &["The answer is 7."]).await;
    let driving = client(server.address);
    let connection = driving.connect().await.expect("the server is reached");
    assert_eq!(connection.server.name, "hanafubuki-agent");

    let session = driving
        .create_session(None, None)
        .await
        .expect("a session is created on the server");
    let answer = drive(&driving, session, "What is the answer?").await;
    assert!(answer.contains("The answer is 7."), "{answer}");

    driving.shutdown().await.ok();
    server.listening.stop();
    shutdown_service(server.service).await;
}

/// Two clients of one server: each drives its own session, and neither sees
/// the other's events.
#[tokio::test(flavor = "multi_thread")]
async fn two_connections_never_see_each_others_sessions() {
    let server = served(
        "app-server-two-clients",
        &["The answer is A.", "The answer is B."],
    )
    .await;
    let first = client(server.address);
    let second = client(server.address);
    first.connect().await.expect("the first is reached");
    second.connect().await.expect("the second is reached");
    let first_session = first.create_session(None, None).await.expect("its session");
    let second_session = second
        .create_session(None, None)
        .await
        .expect("its session");
    assert_ne!(
        first_session, second_session,
        "each connection makes its own"
    );

    let mut first_events = first.subscribe().expect("a subscription");
    let mut second_events = second.subscribe().expect("a subscription");
    first
        .prompt(first_session, "Ask A.")
        .await
        .expect("the prompt is queued");
    second
        .prompt(second_session, "Ask B.")
        .await
        .expect("the prompt is queued");

    // Neither stream carries the other session's id.
    for _ in 0..8 {
        if let Ok(Ok(RemoteEvent::SessionEvent { session_id, .. })) =
            tokio::time::timeout(Duration::from_secs(20), first_events.recv()).await
        {
            assert_eq!(
                session_id,
                first_session.to_string(),
                "the first stream carries only its own session"
            );
        }
        if let Ok(Ok(RemoteEvent::SessionEvent { session_id, .. })) =
            tokio::time::timeout(Duration::from_secs(20), second_events.recv()).await
        {
            assert_eq!(
                session_id,
                second_session.to_string(),
                "the second stream carries only its own session"
            );
        }
    }

    // A session one connection did not create is refused, not served.
    let refused = second
        .prompt(first_session, "Not mine.")
        .await
        .expect_err("another connection's session is refused");
    assert!(refused.contains("does not drive"), "{refused}");

    first.shutdown().await.ok();
    second.shutdown().await.ok();
    server.listening.stop();
    shutdown_service(server.service).await;
}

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
