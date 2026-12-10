//! The connection against a real WebSocket peer: the handshake it sends, a
//! prompt's receipt, the events it reports, and the approval it asks for.

mod support;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use hanafubuki_agent_app_server_client::{
    ApprovalDecider, ApprovalDecision, ApprovalRequest, DecisionFuture, DismissAll,
    RemoteAgentService, RemoteConfig, RemoteEvent,
};
use hanafubuki_agent_foundation::cancellation::CancellationToken;

/// Records the approvals it was asked to decide and answers with `outcome`.
struct Fixed {
    outcome: ApprovalDecision,
    asked: Arc<Mutex<Vec<ApprovalRequest>>>,
}

impl ApprovalDecider for Fixed {
    fn decide<'a>(&'a self, request: &'a ApprovalRequest) -> DecisionFuture<'a> {
        self.asked
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .push(request.clone());
        let outcome = self.outcome;
        Box::pin(async move { outcome })
    }
}

fn config(address: std::net::SocketAddr) -> RemoteConfig {
    RemoteConfig {
        url: format!("ws://{address}/sdk"),
        token: Some("secret token".to_string()),
        provider: "deepseek".to_string(),
        model: "deepseek-chat".to_string(),
        request_timeout_seconds: 10,
        ..RemoteConfig::default()
    }
}

fn service(
    address: std::net::SocketAddr,
    outcome: ApprovalDecision,
) -> (RemoteAgentService, Arc<Mutex<Vec<ApprovalRequest>>>) {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let decider = Arc::new(Fixed {
        outcome,
        asked: asked.clone(),
    });
    (
        RemoteAgentService::new(
            config(address),
            decider,
            Arc::new(DismissAll),
            CancellationToken::default(),
        ),
        asked,
    )
}

#[tokio::test]
async fn a_prompt_is_queued_and_its_session_events_arrive() {
    let (address, script) = support::start_peer().await;
    let (client, _asked) = service(address, ApprovalDecision::AllowOnce);
    let connection = client.connect().await.expect("the peer is reached");
    assert_eq!(connection.server.name, "hanafubuki-agent");
    assert_eq!(connection.server.version, "0.2.3");
    let mut events = client.subscribe().expect("a subscription");

    let receipt = client
        .prompt(1, "hello")
        .await
        .expect("the prompt is queued");
    assert_eq!(receipt.turn_id, "1");
    assert_eq!(receipt.generation, 1);

    let initialize = script.params_of("initialize").expect("initialize was sent");
    // No working directory: a peer's workspace belongs to a session, and
    // `/cd` sets it per session (`/docs/remote-control-protocol#interface`).
    assert!(initialize.get("cwd").is_none(), "{initialize}");
    assert_eq!(initialize["protocolVersion"], 1);
    assert_eq!(initialize["capabilities"]["approvalRequests"], true);

    let event = tokio::time::timeout(Duration::from_secs(5), events.recv())
        .await
        .expect("an event arrives")
        .expect("the stream is open");
    assert_eq!(
        event,
        RemoteEvent::SessionEvent {
            session_id: "1".to_string(),
            event: serde_json::json!({ "kind": "turn/started" }),
        }
    );
    assert_eq!(event.session_id(), Some("1"));
}

#[tokio::test]
async fn an_approval_without_a_decider_is_rejected() {
    let (address, script) = support::start_peer().await;
    let client = RemoteAgentService::rejecting(config(address), CancellationToken::default());
    client.connect().await.expect("the peer is reached");

    client
        .prompt(1, "run it")
        .await
        .expect("the prompt is queued");

    assert_eq!(approval_answer(&script).await["decision"], "deny");
}

#[tokio::test]
async fn a_decider_decides_the_approval_it_is_asked_about() {
    let (address, script) = support::start_peer().await;
    let (client, asked) = service(address, ApprovalDecision::AllowOnce);
    client.connect().await.expect("the peer is reached");

    client
        .prompt(1, "run it")
        .await
        .expect("the prompt is queued");

    assert_eq!(approval_answer(&script).await["decision"], "allow_once");
    let asked = asked
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .clone();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].action["name"], "shell");
    assert_eq!(asked[0].request_id, "7");
    assert!(asked[0].offers_allow_for_session);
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
        .prompt(1, "hi")
        .await
        .expect_err("there is no connection");
    assert!(error.contains("not connected"), "{error}");
}

/// The client's answer to the server's approval request, which it sends as
/// `approval/answer`.
async fn approval_answer(script: &support::Script) -> serde_json::Value {
    for _ in 0..200 {
        if let Some(params) = script.params_of("approval/answer") {
            return params;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the client never answered the approval request");
}
/// A decider that waits for a person, as a terminal's does: it holds the
/// decision until the test releases it.
struct Waits {
    release: tokio::sync::Mutex<Option<tokio::sync::oneshot::Receiver<()>>>,
    decision: ApprovalDecision,
}

impl ApprovalDecider for Waits {
    fn decide<'a>(&'a self, _request: &'a ApprovalRequest) -> DecisionFuture<'a> {
        Box::pin(async move {
            let waiting = self.release.lock().await.take();
            if let Some(waiting) = waiting {
                let _ = waiting.await;
            }
            self.decision
        })
    }
}

/// A decider that waits for a person does not hold the connection: the peer
/// keeps being served meanwhile, which is what makes a person deciding
/// possible at all.
#[tokio::test]
async fn a_pending_approval_does_not_hold_the_connection() {
    let (address, script) = support::start_peer().await;
    let (release, waiting) = tokio::sync::oneshot::channel();
    let decider = Arc::new(Waits {
        release: tokio::sync::Mutex::new(Some(waiting)),
        decision: ApprovalDecision::AllowOnce,
    });
    let client = RemoteAgentService::new(
        config(address),
        decider,
        Arc::new(DismissAll),
        CancellationToken::default(),
    );
    client.connect().await.expect("the peer is reached");
    let mut events = client.subscribe().expect("a subscription");

    client
        .prompt(1, "run it")
        .await
        .expect("the prompt is queued");
    // The approval is pending: nothing has been answered yet.
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(
        script.params_of("approval/answer").is_none(),
        "the decision is still with the person"
    );

    // The loop still serves the peer: a frame pushed while the decision is
    // pending arrives.
    script
        .push(serde_json::json!({
            "jsonrpc": "2.0",
            "method": "session/event",
            "params": {
                "sessionId": 1,
                "event": { "kind": "turn/started", "sequence": 99 }
            },
        }))
        .await;
    let event = tokio::time::timeout(Duration::from_secs(10), events.recv())
        .await
        .expect("the connection still delivers events")
        .expect("the stream is open");
    assert!(
        matches!(event, RemoteEvent::SessionEvent { .. }),
        "the frame was read while the decision waited"
    );

    // The person answers, and the decision goes back.
    let _ = release.send(());
    assert_eq!(approval_answer(&script).await["decision"], "allow_once");
}
