//! The first acceptance criterion: one process is both the server and the
//! client. An Agent serves the app-server protocol over an in-memory carrier
//! and a client that speaks the same protocol drives a turn through it.

use std::sync::Arc;
use std::time::Duration;

use hanafubuki_agent::test_support::{
    assistant_events, configure_test_provider, service_with_host, test_host, TEST_SHUTDOWN_DEADLINE,
};
use hanafubuki_agent_app_server::{AppServer, AppServerOptions};
use hanafubuki_agent_app_server_protocol::error::PROTOCOL_VERSION;
use hanafubuki_agent_app_server_protocol::frame::LineDecoder;
use hanafubuki_agent_app_server_protocol::frame::{Frame, RequestId};
use hanafubuki_agent_app_server_protocol::method;
use hanafubuki_agent_app_server_protocol::payload::{
    ClientCapabilities, ContentBlock, InitializeParams, ServerInfo, SessionCreateResult,
    SessionEventParams, SessionPromptParams, SessionPromptResult,
};
use hanafubuki_agent_plugin_remote::CarrierMessage as Message;
use serde_json::Value;

/// The same Agent and the same protocol over a different carrier: channels of
/// `Message`s rather than frames. It is the path `hanafubuki-agent-cli`'s
/// `--in-process` takes, and the one a host that drives its own Agent through
/// the protocol uses — so it is tested where the protocol is, not where the
/// one command that turns it on lives.
#[tokio::test]
async fn a_client_over_channels_reaches_the_agent_in_this_process() {
    use hanafubuki_agent::{AgentCancellationToken, RemoteAgentService, RemoteConfig};

    let (service, _paths, _config) =
        service_with_host("app-server-channels", test_host, |_, config| {
            configure_test_provider(config, "http://127.0.0.1:1", None);
        });
    let options = AppServerOptions {
        server: ServerInfo {
            name: "hanafubuki-agent".to_string(),
            version: env!("CARGO_PKG_VERSION").to_string(),
        },
    };

    // The server reads frames; the client writes lines. These two carry
    // between the representations.
    let (to_server, mut server_inbound) = tokio::sync::mpsc::unbounded_channel::<Message>();
    let (from_server, client_reads) = tokio::sync::mpsc::unbounded_channel::<Message>();
    let (frames_in, carrier_inbound) = tokio::sync::mpsc::unbounded_channel::<Frame>();
    let (carrier_outbound, mut frames_out) = tokio::sync::mpsc::unbounded_channel::<Frame>();

    tokio::spawn(async move {
        let mut decoder = LineDecoder::new();
        while let Some(message) = server_inbound.recv().await {
            let Message::Text(text) = message else {
                continue;
            };
            let (completed, _skipped) = decoder.push(text.as_str().as_bytes());
            for frame in completed {
                if frames_in.send(frame).is_err() {
                    return;
                }
            }
        }
    });
    tokio::spawn(async move {
        while let Some(frame) = frames_out.recv().await {
            let Ok(line) = frame.to_line() else {
                continue;
            };
            if from_server.send(Message::Text(line.into())).is_err() {
                return;
            }
        }
    });

    let serving = tokio::spawn(async move {
        let mut server = AppServer::new(Arc::new(service), options);
        let carrier = hanafubuki_agent_app_server::transport::Carrier {
            management: true,
            inbound: carrier_inbound,
            outbound: carrier_outbound,
            running: Box::pin(std::future::ready(Ok(()))),
        };
        let _ = server.serve(carrier).await;
    });

    let client =
        RemoteAgentService::rejecting(RemoteConfig::default(), AgentCancellationToken::default());
    let connection = client
        .connect_over(client_reads, to_server, "in-process")
        .await
        .expect("the in-process Agent was reached");
    assert_eq!(connection.server.name, "hanafubuki-agent");

    // What the server answers about the Agent itself, which needs no turn.
    let roles = client
        .roles()
        .await
        .expect("the roles were read over the channels");
    assert!(
        roles.as_array().is_some_and(|roles| !roles.is_empty()),
        "`default` is always a role: {roles}"
    );

    serving.abort();
}

/// A client of the protocol: it sends requests and reads what comes back.
struct Client {
    to_server: tokio::sync::mpsc::UnboundedSender<Frame>,
    from_server: tokio::sync::mpsc::UnboundedReceiver<Frame>,
    next: i64,
    /// The events that arrived while an answer was being waited for.
    events: Vec<SessionEventParams>,
}

impl Client {
    /// The handshake every connection opens with.
    async fn initialize(&mut self) {
        let initialized = self
            .call(
                method::METHOD_INITIALIZE,
                serde_json::to_value(InitializeParams {
                    protocol_version: PROTOCOL_VERSION,
                    capabilities: ClientCapabilities::default(),
                    client_info: None,
                })
                .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(initialized["serverInfo"]["name"], "hanafubuki-agent");
    }

    /// Waits until the turn of `session_id` ends, and answers with the event
    /// that ended it.
    async fn turn_ends(&mut self, session_id: u64) -> SessionEventParams {
        loop {
            let event = self
                .next_event(session_id)
                .await
                .expect("the turn reports its events");
            let kind = event.event["kind"]["type"].as_str().unwrap_or_default();
            if matches!(kind, "turn_cancelled" | "turn_failed") {
                panic!("the turn ended as {kind}: {}", event.event);
            }
            if kind == "turn_completed" {
                return event;
            }
        }
    }

    async fn shutdown(&mut self) {
        let _ = self
            .call(method::METHOD_SHUTDOWN, serde_json::json!({}))
            .await;
    }

    async fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        self.next += 1;
        let id = RequestId::Number(self.next);
        self.to_server
            .send(Frame::request(id.clone(), method, Some(params)))
            .map_err(|_| "the server stopped".to_string())?;
        loop {
            let frame = tokio::time::timeout(Duration::from_secs(60), self.from_server.recv())
                .await
                .map_err(|_| format!("`{method}` was not answered"))?
                .ok_or_else(|| "the server stopped".to_string())?;
            match frame {
                Frame::Response {
                    id: answered,
                    result,
                    error,
                    ..
                } if answered == id => {
                    if let Some(error) = error {
                        return Err(error.message);
                    }
                    return Ok(result.unwrap_or(Value::Null));
                }
                // Notifications (and other requests) arrive beside the
                // answer; a real client dispatches them, this one keeps the
                // events for `next_event`.
                frame if frame.method_name() == Some(method::METHOD_SESSION_EVENT) => {
                    if let Ok(event) =
                        serde_json::from_value(frame.params().cloned().unwrap_or(Value::Null))
                    {
                        self.events.push(event);
                    }
                    continue;
                }
                _ => continue,
            }
        }
    }

    /// The next `session.event` for `session_id`, decoded.
    async fn next_event(&mut self, session_id: u64) -> Option<SessionEventParams> {
        if let Some(index) = self
            .events
            .iter()
            .position(|event| event.session_id == session_id)
        {
            return Some(self.events.remove(index));
        }
        loop {
            let frame = tokio::time::timeout(Duration::from_secs(60), self.from_server.recv())
                .await
                .ok()??;
            if frame.method_name() != Some(method::METHOD_SESSION_EVENT) {
                continue;
            }
            let params: SessionEventParams =
                serde_json::from_value(frame.params().cloned().unwrap_or(Value::Null)).ok()?;
            if params.session_id == session_id {
                return Some(params);
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn one_process_drives_a_real_turn_through_the_protocol() {
    // Put the search term beyond both the row preview and the first
    // detail chunk, with a multibyte character at the chunk boundary.
    let answer = format!("{} The answer is 42.", "界".repeat(180_000));
    let server = hanafubuki_agent::test_support::FakeServer::start(vec![(
        assistant_events(&answer),
        Duration::ZERO,
    )])
    .await;
    let (service, _paths, _config) =
        service_with_host("app-server-one-process", test_host, |_, config| {
            configure_test_provider(config, &server.base_url, None);
            // Its title request would take the one scripted answer.
            config.set_plugin_disabled("titles", true).unwrap();
        });
    service.start_plugins().await;

    let peer = hanafubuki_agent_app_server::transport::memory::carrier();
    let mut app_server = AppServer::new(
        Arc::new(service.clone()),
        AppServerOptions {
            server: hanafubuki_agent_app_server_protocol::payload::ServerInfo {
                name: "hanafubuki-agent".into(),
                version: "0.0.0".into(),
            },
        },
    );
    let serving = tokio::spawn(async move { app_server.serve(peer.carrier).await });

    let mut client = Client {
        to_server: peer.to_server,
        from_server: peer.from_server,
        next: 0,
        events: Vec::new(),
    };
    let initialized = client
        .call(
            method::METHOD_INITIALIZE,
            serde_json::to_value(InitializeParams {
                protocol_version: PROTOCOL_VERSION,
                capabilities: ClientCapabilities::default(),
                client_info: None,
            })
            .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        initialized["serverInfo"]["name"], "hanafubuki-agent",
        "{initialized}"
    );

    let created: SessionCreateResult = serde_json::from_value(
        client
            .call(method::METHOD_SESSION_CREATE, serde_json::json!({}))
            .await
            .unwrap(),
    )
    .unwrap();
    let receipt: SessionPromptResult = serde_json::from_value(
        client
            .call(
                method::METHOD_SESSION_PROMPT,
                serde_json::to_value(SessionPromptParams {
                    session_id: created.session_id,
                    content_blocks: vec![ContentBlock::Text {
                        text: "What is the answer?".into(),
                    }],
                    time_zone: None,
                })
                .unwrap(),
            )
            .await
            .unwrap(),
    )
    .unwrap();
    assert!(!receipt.turn_id.is_empty(), "a receipt names the turn");

    // The turn's own progress arrives as `session.event`, until its end.
    let mut saw_text = false;
    loop {
        let event = client
            .next_event(created.session_id)
            .await
            .expect("the turn reports its events");
        let kind = event.event["kind"]["type"].as_str().unwrap_or_default();
        saw_text |= event.event.to_string().contains("The answer is 42.");
        if kind == "turn_completed" {
            break;
        }
        if matches!(kind, "turn_cancelled" | "turn_failed") {
            panic!("the turn ended as {kind}: {}", event.event);
        }
    }
    assert!(saw_text, "the client saw the turn's answer arrive");
    assert_eq!(initialized["trajectory"], true);
    use hanafubuki_agent::trajectory::{
        DetailSection, TrajectoryDetailRequest, TrajectoryPage, TrajectoryPageRequest,
    };
    let mut query =
        TrajectoryPageRequest::latest(hanafubuki_agent::AgentSessionId::new(created.session_id), 1);
    query.search = Some("answer is 42".into());
    loop {
        let page: TrajectoryPage = serde_json::from_value(
            client
                .call(
                    method::METHOD_SESSION_TRAJECTORY_PAGE,
                    serde_json::to_value(&query).unwrap(),
                )
                .await
                .unwrap(),
        )
        .unwrap();
        assert_eq!(page, service.trajectory_page(query.clone()).await.unwrap());
        query.history.through_revision = Some(page.through_revision);
        query.end_ordinal = page.end_ordinal;
        if let Some(&key) = page.matches.first() {
            let mut detail = TrajectoryDetailRequest {
                page: query,
                key,
                section: DetailSection::Output,
                offset: 0,
            };
            let mut text = String::new();
            loop {
                let reply = client
                    .call(
                        method::METHOD_SESSION_TRAJECTORY_DETAIL,
                        serde_json::to_value(&detail).unwrap(),
                    )
                    .await
                    .unwrap();
                assert_eq!(
                    reply,
                    serde_json::to_value(service.trajectory_detail(detail.clone()).await.unwrap())
                        .unwrap()
                );
                assert_eq!(reply["truncated"], false);
                text.push_str(reply["text"].as_str().unwrap());
                let Some(next) = reply["nextOffset"].as_u64() else {
                    break;
                };
                assert!(next as usize > detail.offset);
                assert_eq!(next as usize, text.len());
                detail.offset = next as usize;
            }
            assert_ne!(detail.offset, 0, "the answer was split across frames");
            assert_eq!(text, answer);
            detail.offset = 1;
            let error = client
                .call(
                    method::METHOD_SESSION_TRAJECTORY_DETAIL,
                    serde_json::to_value(&detail).unwrap(),
                )
                .await
                .unwrap_err();
            assert!(error.contains("invalid detail offset"), "{error}");
            break;
        }
        query.history.cursor = page.older_cursor;
        assert!(query.history.cursor.is_some());
    }
    assert_eq!(server.requests().len(), 1);

    client
        .call(method::METHOD_SHUTDOWN, serde_json::json!({}))
        .await
        .unwrap();
    let _ = tokio::time::timeout(Duration::from_secs(30), serving).await;
    let _ = TEST_SHUTDOWN_DEADLINE;
    hanafubuki_agent::test_support::shutdown_service(service).await;
}

/// A server that is a new process over the same data directory finds the
/// sessions the one before it left: `session/resume` loads one from the
/// disk, and says whether it came back with a model to run a turn with.
#[tokio::test(flavor = "multi_thread")]
async fn a_restarted_server_resumes_the_sessions_of_the_process_before_it() {
    let server = hanafubuki_agent::test_support::FakeServer::start(vec![
        (assistant_events("Before the restart."), Duration::ZERO),
        (assistant_events("After the restart."), Duration::ZERO),
    ])
    .await;
    let (service, paths, config) =
        service_with_host("app-server-restart", test_host, |_, config| {
            configure_test_provider(config, &server.base_url, None);
            config.set_plugin_disabled("titles", true).unwrap();
        });
    service.start_plugins().await;

    let peer = hanafubuki_agent_app_server::transport::memory::carrier();
    let mut app_server = AppServer::new(
        Arc::new(service.clone()),
        AppServerOptions {
            server: hanafubuki_agent_app_server_protocol::payload::ServerInfo {
                name: "hanafubuki-agent".into(),
                version: "0.0.0".into(),
            },
        },
    );
    tokio::spawn(async move { app_server.serve(peer.carrier).await });
    let mut client = Client {
        to_server: peer.to_server,
        from_server: peer.from_server,
        next: 0,
        events: Vec::new(),
    };
    client.initialize().await;
    let created: SessionCreateResult = serde_json::from_value(
        client
            .call(method::METHOD_SESSION_CREATE, serde_json::json!({}))
            .await
            .unwrap(),
    )
    .unwrap();
    client
        .call(
            method::METHOD_SESSION_PROMPT,
            serde_json::json!({
                "sessionId": created.session_id,
                "contentBlocks": [{ "type": "text", "text": "Before?" }],
            }),
        )
        .await
        .unwrap();
    client.turn_ends(created.session_id).await;
    client.shutdown().await;
    hanafubuki_agent::test_support::shutdown_service(service).await;

    // A second Agent over the same storage, as a new process has: nothing
    // of the first one's memory is here.
    let restarted =
        hanafubuki_agent::test_support::reopen_service(config, test_host(&paths), &paths);
    let peer = hanafubuki_agent_app_server::transport::memory::carrier();
    let mut app_server = AppServer::new(
        Arc::new(restarted.clone()),
        AppServerOptions {
            server: hanafubuki_agent_app_server_protocol::payload::ServerInfo {
                name: "hanafubuki-agent".into(),
                version: "0.0.0".into(),
            },
        },
    );
    tokio::spawn(async move { app_server.serve(peer.carrier).await });
    let mut client = Client {
        to_server: peer.to_server,
        from_server: peer.from_server,
        next: 0,
        events: Vec::new(),
    };
    client.initialize().await;
    let resumed = client
        .call(
            method::METHOD_SESSION_RESUME,
            serde_json::json!({ "sessionId": created.session_id }),
        )
        .await
        .expect("a session on the disk is resumable by the process after it");
    assert_eq!(
        resumed["hasModel"], true,
        "its own Provider is still configured: {resumed}"
    );
    assert_eq!(resumed["snapshot"]["model"], "fixture-model", "{resumed}");

    let classic = client
        .call(
            method::METHOD_HISTORY_PRESENTED_PAGE,
            serde_json::json!({
                "sessionId": created.session_id, "direction":"descending", "pageSize":200
            }),
        )
        .await
        .unwrap();
    let entries = classic["items"].as_array().unwrap();
    assert!(entries
        .iter()
        .any(|item| item["type"] == "assistant" && item["value"] == "Before the restart."));
    assert!(entries.iter().all(|item| item["type"] != "turnTiming"
        && (item["type"] != "finalAnswer" || item["value"].get("messageId").is_none())));

    // And it continues to work: a turn on the resumed session runs here.
    client
        .call(
            method::METHOD_SESSION_PROMPT,
            serde_json::json!({
                "sessionId": created.session_id,
                "contentBlocks": [{ "type": "text", "text": "After?" }],
            }),
        )
        .await
        .unwrap();
    let mut saw_text = false;
    loop {
        let event = client
            .next_event(created.session_id)
            .await
            .expect("the resumed turn reports its events");
        let kind = event.event["kind"]["type"].as_str().unwrap_or_default();
        saw_text |= event.event.to_string().contains("After the restart.");
        if kind == "turn_completed" {
            break;
        }
        if matches!(kind, "turn_cancelled" | "turn_failed") {
            panic!("the resumed turn ended as {kind}: {}", event.event);
        }
    }
    assert!(
        saw_text,
        "the resumed session ran a turn and answered in it"
    );
    client.shutdown().await;
    hanafubuki_agent::test_support::shutdown_service(restarted).await;
}
