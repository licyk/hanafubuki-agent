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
async fn installation_outlives_the_ordinary_check_timeout_and_still_receives_its_result() {
    use hanafubuki_agent_app_server_protocol::{
        maintenance::{MaintenanceAction, MaintenanceParams, MaintenanceReport},
        method::METHOD_MAINTENANCE,
    };
    let (address, script) = support::start_peer().await;
    let mut options = config(address);
    options.request_timeout_seconds = 1;
    let client = RemoteAgentService::rejecting(options, CancellationToken::default());
    client.connect().await.unwrap();
    let call = |action| {
        let client = &client;
        async move {
            client
                .request::<_, MaintenanceReport>(METHOD_MAINTENANCE, &MaintenanceParams { action })
                .await
        }
    };
    let install = call(MaintenanceAction::Update);
    tokio::pin!(install);
    tokio::select! {
        biased;
        early = &mut install => panic!("installation ended before the server answered: {early:?}"),
        check = call(MaintenanceAction::CheckUpdates) => assert!(check.unwrap_err().contains("timed out")),
        _ = tokio::time::sleep(Duration::from_secs(5)) => panic!("the check did not time out"),
    }
    let request = script
        .received()
        .into_iter()
        .find(|message| message["params"]["action"] == "update")
        .unwrap();
    script
        .push(serde_json::json!({
            "jsonrpc": "2.0", "id": request["id"],
            "result": {"output": "installed", "code": 0}
        }))
        .await;
    let report = tokio::time::timeout(Duration::from_secs(5), install)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(report.output, "installed");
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
    assert_eq!(
        initialize["protocolVersion"],
        hanafubuki_agent_app_server_protocol::error::PROTOCOL_VERSION
    );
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
async fn incompatible_peer_reports_its_product_version_without_opening_a_session() {
    use hanafubuki_agent_app_server_client::CarrierMessage;
    use hanafubuki_agent_app_server_protocol::error::{RpcError, PROTOCOL_VERSION};
    use serde_json::{json, Value};
    use tokio::sync::mpsc::unbounded_channel;
    let client =
        RemoteAgentService::rejecting(RemoteConfig::default(), CancellationToken::default());
    let (to_client, incoming) = unbounded_channel();
    let (outgoing, mut from_client) = unbounded_channel::<CarrierMessage>();
    let other = PROTOCOL_VERSION + 1;
    let peer = async {
        for protocol in [PROTOCOL_VERSION, other] {
            let frame = from_client.recv().await.unwrap();
            let request: Value = serde_json::from_str(frame.to_text().unwrap()).unwrap();
            assert_eq!(request["method"], "initialize");
            assert_eq!(request["params"]["protocolVersion"], protocol);
            let mut reply = json!({"jsonrpc":"2.0","id":request["id"]});
            if protocol == PROTOCOL_VERSION {
                reply["error"] = json!(RpcError::incompatible_version(other, Some(protocol)));
            } else {
                reply["result"] = json!({"serverInfo":{"name":"agent","version":"4.5.6"},"protocolVersion":other});
            }
            to_client
                .send(CarrierMessage::text(format!("{reply}\n")))
                .unwrap();
        }
    };
    let (result, ()) = tokio::join!(client.connect_over(incoming, outgoing, "test"), peer);
    assert!(result.unwrap_err().contains("Remote server 4.5.6"));
    assert!(client.connected().is_none());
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

#[tokio::test]
async fn endpoint_secrets_stay_out_of_connection_status_and_errors() {
    let (address, _script) = support::start_peer().await;
    let mut config = config(address);
    config.url = format!("ws://{address}/sdk?key=query-secret");
    let client = RemoteAgentService::rejecting(config.clone(), Default::default());
    let display = format!("ws://{address}/sdk");
    assert_eq!(client.url(), display);
    assert_eq!(client.connect().await.unwrap().url, display);
    assert_eq!(client.connected().unwrap().url, display);
    client.disconnect();
    config.url = "wss://name:user-secret@localhost:1/sdk?key=query-secret".into();
    let diagnostic = format!("{config:?}");
    let client = RemoteAgentService::rejecting(config, Default::default());
    let error = client.connect().await.unwrap_err();
    for reported in [&diagnostic, &client.url(), &error] {
        assert!(!reported.contains("user-secret"));
        assert!(!reported.contains("query-secret"));
        assert!(!reported.contains("secret token"));
    }
}

/// `settings.changed` and `interface.changed` carry the revision of the
/// change; a peer that sends no revision reads as revision zero.
#[tokio::test]
async fn settings_and_interface_notices_carry_their_revision() {
    let (address, script) = support::start_peer().await;
    let client = RemoteAgentService::rejecting(config(address), CancellationToken::default());
    client.connect().await.expect("the peer is reached");
    let mut events = client.subscribe().expect("a subscription");
    for frame in [
        serde_json::json!({
            "jsonrpc": "2.0", "method": "settings.changed", "params": {"revision": 42},
        }),
        serde_json::json!({
            "jsonrpc": "2.0", "method": "interface.changed", "params": {"revision": 9},
        }),
        serde_json::json!({
            "jsonrpc": "2.0", "method": "settings.changed", "params": {},
        }),
    ] {
        script.push(frame).await;
    }
    for expected in [
        RemoteEvent::SettingsChanged { revision: 42 },
        RemoteEvent::InterfaceChanged { revision: 9 },
        RemoteEvent::SettingsChanged { revision: 0 },
    ] {
        let event = tokio::time::timeout(Duration::from_secs(5), events.recv())
            .await
            .expect("the notice arrives")
            .expect("the stream is open");
        assert_eq!(event, expected);
    }
}

#[tokio::test]
async fn wss_rejects_an_untrusted_peer_before_sending_the_token() {
    use base64::{engine::general_purpose::STANDARD, Engine};
    use rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer};
    // A public loopback test identity, signed by no platform trust anchor.
    let cert = CertificateDer::from(STANDARD.decode("MIIBmTCCAT+gAwIBAgIUay+ECZEc829BPm1kRQiw0xYjAWgwCgYIKoZIzj0EAwIwFDESMBAGA1UEAwwJbG9jYWxob3N0MB4XDTI2MTIxMDExNDQzNFoXDTM2MTIwNzExNDQzNFowFDESMBAGA1UEAwwJbG9jYWxob3N0MFkwEwYHKoZIzj0CAQYIKoZIzj0DAQcDQgAE/+1FGHSLDa5lB54cVYoZZE2LDHJLlcMyPbsdGQ3scV160nNalxg3/nyZjII4dd/WjYEvRCH1tRPsqjoa6orFvqNvMG0wHQYDVR0OBBYEFNdeI6FB0cznEwDOLok539cR75Y8MB8GA1UdIwQYMBaAFNdeI6FB0cznEwDOLok539cR75Y8MA8GA1UdEwEB/wQFMAMBAf8wGgYDVR0RBBMwEYIJbG9jYWxob3N0hwR/AAABMAoGCCqGSM49BAMCA0gAMEUCIA6I5b02DDd193tmBdUDarflxAHSVdYbTBpQ8s0kL7VAAiEAuOmVDs7BgCi8lKdO74kDtYVxhp4CRO2vACpK3jfO0cI=").unwrap());
    let key = PrivatePkcs8KeyDer::from(STANDARD.decode("MIGHAgEAMBMGByqGSM49AgEGCCqGSM49AwEHBG0wawIBAQQgBXeOkDSRTGRuJ1o9wAAuKKRbFw9K6oIAgd8dHSGX8RuhRANCAAT/7UUYdIsNrmUHnhxVihlkTYsMckuVwzI9ux0ZDexxXXrSc1qXGDf+fJmMgjh139aNgS9EIfW1E+yqOhrqisW+").unwrap());
    let tls = rustls::ServerConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .unwrap()
    .with_no_client_auth()
    .with_single_cert(vec![cert], key.into())
    .unwrap();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let peer = tokio::task::spawn_blocking(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let mut server = rustls::ServerConnection::new(Arc::new(tls)).unwrap();
        assert!(server.complete_io(&mut socket).is_err());
        assert!(server.is_handshaking());
    });
    let client = RemoteAgentService::rejecting(
        RemoteConfig {
            url: format!("wss://{addr}/sdk?key=private"),
            ..config(addr)
        },
        Default::default(),
    );
    let error = client.connect().await.unwrap_err();
    assert!(error.to_lowercase().contains("certificate"), "{error}");
    assert!(!error.contains("private"));
    peer.await.unwrap();
}
