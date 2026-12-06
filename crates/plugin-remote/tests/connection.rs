//! The connection against a real WebSocket peer: the handshake it sends, a
//! prompt's receipt, the events it reports, and the approval it asks for.

mod support;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use hanafubuki_agent_contracts::CancellationToken;
use hanafubuki_agent_plugin_remote::{
    ApprovalDecider, ApprovalOutcome, ApprovalRequest, RemoteAgentService, RemoteConfig,
    RemoteEvent,
};

/// Records the approvals it was asked to decide and answers with `outcome`.
struct Fixed {
    outcome: ApprovalOutcome,
    asked: Arc<Mutex<Vec<ApprovalRequest>>>,
}

impl ApprovalDecider for Fixed {
    fn decide(&self, request: &ApprovalRequest) -> ApprovalOutcome {
        self.asked
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .push(request.clone());
        self.outcome
    }
}

fn config(address: std::net::SocketAddr) -> RemoteConfig {
    RemoteConfig {
        url: format!("ws://{address}/sdk"),
        token: Some("secret token".to_string()),
        cwd: "/work".to_string(),
        provider: "deepseek".to_string(),
        model: "deepseek-chat".to_string(),
        request_timeout_seconds: 10,
        ..RemoteConfig::default()
    }
}

fn service(
    address: std::net::SocketAddr,
    outcome: ApprovalOutcome,
) -> (RemoteAgentService, Arc<Mutex<Vec<ApprovalRequest>>>) {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let decider = Arc::new(Fixed {
        outcome,
        asked: asked.clone(),
    });
    (
        RemoteAgentService::new(config(address), decider, CancellationToken::default()),
        asked,
    )
}

#[tokio::test]
async fn a_prompt_is_queued_and_its_session_events_arrive() {
    let (address, script) = support::start_peer().await;
    let (client, _asked) = service(address, ApprovalOutcome::AllowedOnce);
    let connection = client.connect().await.expect("the peer is reached");
    assert_eq!(connection.server.name, "dsh");
    assert_eq!(connection.server.version, "0.2.3");
    let mut events = client.subscribe().expect("a subscription");

    let receipt = client
        .prompt("session-1", "hello")
        .await
        .expect("the prompt is queued");
    assert_eq!(receipt.message_id, "msg-1");

    let initialize = script.params_of("initialize").expect("initialize was sent");
    assert_eq!(initialize["cwd"], "/work");
    assert_eq!(initialize["provider"], "deepseek");
    assert_eq!(initialize["model"], "deepseek-chat");
    assert_eq!(initialize["approvalRequests"], true);

    let event = tokio::time::timeout(Duration::from_secs(5), events.recv())
        .await
        .expect("an event arrives")
        .expect("the stream is open");
    assert_eq!(
        event,
        RemoteEvent::SessionEvent {
            session_id: "session-1".to_string(),
            event: serde_json::json!({ "kind": "turn/started" }),
        }
    );
    assert_eq!(event.session_id(), Some("session-1"));
}

#[tokio::test]
async fn an_approval_without_a_decider_is_rejected() {
    let (address, script) = support::start_peer().await;
    let client = RemoteAgentService::rejecting(config(address), CancellationToken::default());
    client.connect().await.expect("the peer is reached");

    client
        .prompt("session-1", "run it")
        .await
        .expect("the prompt is queued");

    assert_eq!(approval_answer(&script).await["outcome"], "rejected");
}

#[tokio::test]
async fn a_decider_decides_the_approval_it_is_asked_about() {
    let (address, script) = support::start_peer().await;
    let (client, asked) = service(address, ApprovalOutcome::AllowedOnce);
    client.connect().await.expect("the peer is reached");

    client
        .prompt("session-1", "run it")
        .await
        .expect("the prompt is queued");

    assert_eq!(approval_answer(&script).await["outcome"], "allowed-once");
    let asked = asked
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .clone();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].tool_name, "shell");
    assert_eq!(asked[0].call_id.as_deref(), Some("call-1"));
}

#[tokio::test]
async fn an_unreachable_peer_is_an_error_not_a_panic() {
    let client = RemoteAgentService::rejecting(
        RemoteConfig {
            url: "ws://127.0.0.1:1/sdk".to_string(),
            ..RemoteConfig::default()
        },
        CancellationToken::default(),
    );
    let error = client.connect().await.expect_err("nothing listens there");
    assert!(error.contains("127.0.0.1:1"), "{error}");
}

#[tokio::test]
async fn a_call_before_connecting_says_so() {
    let client =
        RemoteAgentService::rejecting(RemoteConfig::default(), CancellationToken::default());
    let error = client
        .prompt("session-1", "hi")
        .await
        .expect_err("there is no connection");
    assert!(error.contains("not connected"), "{error}");
}

/// The client's answer to the peer's approval request.
async fn approval_answer(script: &support::Script) -> serde_json::Value {
    for _ in 0..200 {
        if let Some(answer) = script
            .received()
            .into_iter()
            .find(|frame| frame.get("id").and_then(serde_json::Value::as_u64) == Some(9001))
        {
            return answer["result"].clone();
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the client never answered the approval request");
}
