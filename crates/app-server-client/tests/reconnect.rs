//! A subscription is on the service, not on one connection: what a peer
//! reports after a reconnect reaches a listener taken before the drop. That
//! is what lets an interface follow a turn the peer kept running.

mod support;

use std::time::Duration;

use hanafubuki_agent_app_server_client::{RemoteAgentService, RemoteConfig, RemoteEvent};
use hanafubuki_agent_foundation::cancellation::CancellationToken;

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

fn service(address: std::net::SocketAddr) -> RemoteAgentService {
    let mut config = config(address);
    config.reconnect_delay_seconds = 1;
    RemoteAgentService::rejecting(config, CancellationToken::default())
}

/// Waits for one event of the session `session_id`, for up to a second.
async fn next_event(
    events: &mut tokio::sync::broadcast::Receiver<RemoteEvent>,
    session_id: u64,
) -> Option<serde_json::Value> {
    let wanted = session_id.to_string();
    for _ in 0..100 {
        let Ok(event) = tokio::time::timeout(Duration::from_millis(20), events.recv()).await else {
            // Nothing yet: a connection being made is not an event.
            continue;
        };
        let Ok(event) = event else {
            continue;
        };
        if let RemoteEvent::SessionEvent {
            session_id: from,
            event,
        } = event
        {
            if from == wanted {
                return Some(event);
            }
        }
    }
    None
}

#[tokio::test]
async fn a_subscriber_taken_before_a_drop_hears_the_peer_again_after_it() {
    let (address, script) = support::start_peer().await;
    let client = service(address);
    client.connect().await.expect("the peer is reached");
    // Taken while the first connection stands, and never taken again.
    let mut events = client.subscribe().expect("a subscription");

    // The peer goes away, as a dropped tunnel or a restarted server does.
    client.disconnect();
    assert!(client.connected().is_none(), "the connection is gone");
    client.connect().await.expect("the peer is reachable again");

    script
        .push(serde_json::json!({
            "jsonrpc": "2.0",
            "method": "session.event",
            "params": { "sessionId": 5, "event": { "kind": "turn/started", "sequence": 1 } },
        }))
        .await;

    let event = next_event(&mut events, 5)
        .await
        .expect("the event after the drop reaches the listener taken before it");
    assert_eq!(event["kind"], "turn/started");
}

/// The sessions a reconnect resumes are asked for the page the peer serves,
/// so a client driving a peer lists that peer's sessions rather than its own.
#[tokio::test]
async fn the_peer_lists_its_own_sessions() {
    let (address, script) = support::start_peer().await;
    let client = service(address);
    client.connect().await.expect("the peer is reached");
    let page = client
        .list_sessions(serde_json::json!({ "pageSize": 10 }))
        .await
        .expect("the peer lists its sessions");
    assert_eq!(page["sessions"], serde_json::json!([]));
    assert!(script.params_of("session/list").is_some());
}

#[tokio::test]
async fn replacing_an_instance_at_the_same_address_cannot_take_over_its_sessions() {
    let (address, script) = support::start_peer().await;
    *script.instance.lock() = Some("old".into());
    let client = service(address);
    client.connect().await.unwrap();
    client.create_session(None, None).await.unwrap();
    client.disconnect();
    *script.instance.lock() = Some("replacement".into());
    assert!(client
        .connect()
        .await
        .unwrap_err()
        .contains("different daemon instance"));
    assert!(client.connected().is_none());
    assert!(script.params_of("session/resume").is_none());
    *script.instance.lock() = Some("old".into());
    client.connect().await.unwrap();
    assert!(client.resume_driven().await.is_empty());
}
