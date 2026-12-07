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
use hanafubuki_agent_app_server_protocol::frame::{Frame, RequestId};
use hanafubuki_agent_app_server_protocol::method;
use hanafubuki_agent_app_server_protocol::payload::{
    ClientCapabilities, ContentBlock, InitializeParams, SessionCreateResult, SessionEventParams,
    SessionPromptParams, SessionPromptResult,
};
use serde_json::Value;

/// A client of the protocol: it sends requests and reads what comes back.
struct Client {
    to_server: tokio::sync::mpsc::UnboundedSender<Frame>,
    from_server: tokio::sync::mpsc::UnboundedReceiver<Frame>,
    next: i64,
    /// The events that arrived while an answer was being waited for.
    events: Vec<SessionEventParams>,
}

impl Client {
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
    let server = hanafubuki_agent::test_support::FakeServer::start(vec![(
        assistant_events("The answer is 42."),
        Duration::ZERO,
    )])
    .await;
    let (service, paths, _config) =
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
                cwd: paths.app_data_dir.to_string_lossy().to_string(),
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

    client
        .call(method::METHOD_SHUTDOWN, serde_json::json!({}))
        .await
        .unwrap();
    let _ = tokio::time::timeout(Duration::from_secs(30), serving).await;
    let _ = TEST_SHUTDOWN_DEADLINE;
    hanafubuki_agent::test_support::shutdown_service(service).await;
}
