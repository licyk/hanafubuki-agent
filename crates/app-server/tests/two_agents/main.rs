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
    shutdown: Arc<hanafubuki_agent_app_server::ShutdownSignal>,
    address: std::net::SocketAddr,
    listening: hanafubuki_agent_app_server::transport::websocket::Listening,
    service: hanafubuki_agent::AgentApplicationService,
    /// Held for as long as the Agent that answers through it runs: dropping
    /// it stops the model the turn asks.
    _workspace: tempfile::TempDir,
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
    serve_with_host(name, responses, configure, test_host).await
}

async fn serve_with_host(
    name: &str,
    responses: Vec<(Vec<u8>, Duration)>,
    configure: impl FnOnce(&hanafubuki_agent::AgentConfig),
    host: impl FnOnce(&hanafubuki_agent::test_support::TestPaths) -> hanafubuki_agent::AgentHostPorts,
) -> Served {
    let model = hanafubuki_agent::test_support::FakeServer::start(responses).await;
    let mut paths = test_paths(name);
    let workspace = tempfile::tempdir().unwrap();
    paths.managed_instances_dir = workspace.path().to_path_buf();
    let config = hanafubuki_agent::AgentConfig::layered(&paths.config_dir, Default::default());
    configure_test_provider(&config, &model.base_url, None);
    configure(&config);
    config.set_plugin_disabled("titles", true).unwrap();
    config.set_plugin_disabled("remote", true).unwrap();
    let service = reopen_service(config, host(&paths), &paths);
    service.start_plugins().await;
    let serving = Arc::new(service.clone());
    let routes = Arc::new(hanafubuki_agent_app_server::Routes::new());
    let next = std::sync::atomic::AtomicU64::new(1);
    let shutdown = hanafubuki_agent_app_server::ShutdownSignal::new();
    let stopping = shutdown.clone();
    let listening = listen(
        WebSocketOptions::new(
            ([127, 0, 0, 1], 0).into(),
            hanafubuki_agent_websocket_auth::WebsocketAuthPolicy::capability_token("token"),
        ),
        move |carrier| {
            let shutdown = stopping.clone();
            let serving = serving.clone();
            let routes = routes.clone();
            let connection = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            async move {
                let mut server = AppServer::over_process(
                    serving,
                    AppServerOptions {
                        server: ServerInfo {
                            name: "hanafubuki-agent".to_string(),
                            version: "0".to_string(),
                        },
                    },
                    routes,
                    connection,
                    Some(shutdown),
                );
                server.serve(carrier).await
            }
        },
    )
    .await
    .expect("the port is bound");
    let address = listening.address;
    Served {
        shutdown,
        address,
        listening,
        service,
        _model: model,
        _workspace: workspace,
    }
}

/// Waits for a notification matching `done`, within a bounded wait.
pub(crate) async fn wait_for(
    events: &mut tokio::sync::broadcast::Receiver<RemoteEvent>,
    what: &str,
    mut done: impl FnMut(&RemoteEvent) -> bool,
) {
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let event = events.recv().await.unwrap();
            if done(&event) {
                break;
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting for {what}"));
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
    assert_eq!(resumed["control"]["mode"], "shared");
    assert_eq!(resumed["control"]["canWrite"], true);
    // Shared: a second connection joins beside the first, and the first
    // keeps writing. Exclusive control, taken by the second, moves the
    // first to read-only.
    assert!(
        second
            .set_session_control(
                session,
                hanafubuki_agent_app_server_protocol::payload::SessionControlMode::Exclusive,
            )
            .await
            .unwrap()
            .can_write
    );
    assert!(first
        .cancel(session)
        .await
        .unwrap_err()
        .contains("read-only"));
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
    let receipt = client
        .prompt(session_id, text)
        .await
        .expect("the prompt is queued");
    // Only this turn's events count: a completion left over from an earlier
    // turn of the same session is not the answer to this prompt.
    let turn = receipt.turn_id.parse::<u64>().ok();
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
        if let Some(turn) = turn {
            if event.get("turnId").and_then(serde_json::Value::as_u64) != Some(turn) {
                continue;
            }
        }
        if event["kind"]["type"] == "assistant_text_delta" {
            answer.push_str(event["kind"]["delta"].as_str().unwrap());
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
    assert!(refused.contains("does not follow"), "{refused}");

    first.shutdown().await.ok();
    second.shutdown().await.ok();
    server.listening.stop();
    shutdown_service(server.service).await;
}

mod input;
mod operations;
mod sessions;
mod shared;
mod workspace;

mod extensions;
