use super::*;
use crate::app_event::AppEventSender;
use hanafubuki_agent_app_server_client::{CarrierMessage, RemoteAgentService};
use hanafubuki_agent_app_server_protocol::{error::PROTOCOL_VERSION, method};
use serde_json::{json, Value};
use std::time::Duration;
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};

struct Peer {
    to_client: UnboundedSender<CarrierMessage>,
    from_client: UnboundedReceiver<CarrierMessage>,
}

impl Peer {
    async fn connect(remote: &Remote) -> Self {
        let (to_client, incoming) = unbounded_channel();
        let (outgoing, from_client) = unbounded_channel::<CarrierMessage>();
        let mut peer = Peer {
            to_client,
            from_client,
        };
        let handshake = async {
            let request = peer.receive().await;
            peer.send(json!({
                "jsonrpc": "2.0",
                "id": request["id"],
                "result": {
                    "serverInfo": {"name": "agent", "version": env!("CARGO_PKG_VERSION")},
                    "protocolVersion": PROTOCOL_VERSION,
                }
            }));
        };
        let (connected, ()) = tokio::join!(
            remote.service.connect_over(incoming, outgoing, "test"),
            handshake
        );
        connected.unwrap();
        peer
    }

    async fn receive(&mut self) -> Value {
        let frame = tokio::time::timeout(Duration::from_secs(5), self.from_client.recv())
            .await
            .expect("client request")
            .unwrap();
        serde_json::from_str(frame.to_text().unwrap()).unwrap()
    }

    fn send(&self, frame: Value) {
        self.to_client
            .send(CarrierMessage::text(format!("{frame}\n")))
            .unwrap();
    }

    fn notify(&self, sequence: u64) {
        self.send(json!({
            "jsonrpc": "2.0",
            "method": method::METHOD_SESSION_EVENT,
            "params": {"sessionId": 1, "event": event(sequence)},
        }));
    }
}

fn event(sequence: u64) -> Value {
    json!({
        "sessionId": 1, "turnId": 1, "generation": 1, "sequence": sequence,
        "kind": {"type": "sampling_started", "step": sequence},
    })
}

async fn connected() -> (Arc<Remote>, Peer, std::sync::mpsc::Receiver<AppEvent>) {
    let remote = Arc::new(Remote::new(Arc::new(RemoteAgentService::rejecting(
        Default::default(),
        Default::default(),
    ))));
    let peer = Peer::connect(&remote).await;
    let (ui, events) = std::sync::mpsc::channel();
    remote
        .start_events(AppEventSender::new(ui), &tokio::runtime::Handle::current())
        .unwrap();
    (remote, peer, events)
}

fn next(events: &std::sync::mpsc::Receiver<AppEvent>) -> AppEvent {
    let AppEvent::Peer(_, message) = events.recv_timeout(Duration::from_secs(5)).unwrap() else {
        panic!("expected a peer event");
    };
    *message
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn out_of_order_live_notifications_deliver_the_journal_once_in_commit_order() {
    let (remote, mut peer, events) = connected().await;
    peer.notify(39);
    peer.notify(41);
    peer.notify(40);
    let request = peer.receive().await;
    assert_eq!(request["method"], method::METHOD_SESSION_EVENTS);
    assert_eq!(request["params"], json!({"sessionId":1,"fromSequence":39}));
    peer.send(json!({
        "jsonrpc": "2.0",
        "id": request["id"],
        "result": {
            "events": [event(40), event(41)],
            "oldestAvailableSequence": 1,
            "nextSequence": 42,
            "truncated": false,
        }
    }));
    peer.notify(42);

    let local = remote.local_id(1);
    for expected in 39..=42 {
        let AppEvent::Agent(event) = next(&events) else {
            panic!("expected a session event");
        };
        assert_eq!(event.session_id, local);
        assert_eq!(event.sequence.value(), expected);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_replacement_daemon_reuses_the_session_id_but_starts_a_fresh_journal() {
    let (remote, old, events) = connected().await;
    old.notify(42);
    let AppEvent::Agent(previous) = next(&events) else {
        panic!("expected an event from the old daemon");
    };
    drop(old);
    while !matches!(
        next(&events),
        AppEvent::AgentReply(AgentReply::ConnectionLost)
    ) {}
    let replacement = Peer::connect(&remote).await;
    replacement.notify(1);
    replacement.notify(2);
    for expected in 1..=2 {
        let resumed = loop {
            if let AppEvent::Agent(event) = next(&events) {
                break event;
            }
        };
        assert_eq!(resumed.session_id, previous.session_id);
        assert_eq!(resumed.sequence.value(), expected);
    }
}

#[test]
fn startup_sends_independent_reads_together_and_does_not_wait_for_marks() {
    use hanafubuki_agent_settings_types::{AgentProviderRegistrySettings, AgentTuiPreferences};
    let runtime = hanafubuki_agent_runtime::ContainedRuntime::start("startup-test").unwrap();
    let io = runtime.clone();
    runtime.block_on(async move {
        let (remote, mut peer, _events) = connected().await;
        let (tx,_events) = std::sync::mpsc::channel();
        let bridge = crate::agent_bridge::AgentBridge::with_backend(io,None,None,AppEventSender::new(tx),remote);
        let preparing = tokio::spawn(bridge.prepare(None, |_, _| {}));
        let mut pending = std::collections::BTreeMap::new();
        for _ in 0..4 {
            let req=peer.receive().await;
            pending.insert(req["method"].as_str().unwrap().to_owned(),req["id"].clone());
        }
        for (method,result) in [
            (method::METHOD_PROVIDERS_REGISTRY,json!(AgentProviderRegistrySettings::default())),
            (method::METHOD_FS_ROOTS,json!({"roots":["/peer"]})),
            (method::METHOD_TUI_PREFERENCES,json!(AgentTuiPreferences::default())),
        ] {
            peer.send(json!({"jsonrpc":"2.0","id":pending.remove(method).unwrap(),"result":result}));
        }
        let id = pending.remove(method::METHOD_INTERFACE_STATE).unwrap();
        let prepared=tokio::time::timeout(Duration::from_secs(5),preparing).await.unwrap().unwrap().unwrap();
        assert_eq!(prepared.launch, [std::path::PathBuf::from("/peer")]);
        assert!(prepared.themes.unwrap().is_none());
        assert!(prepared.opened.setup_needed.provider);
        assert!(!prepared.tui_state.ready);
        peer.send(json!({"jsonrpc":"2.0","id":id,"result":hanafubuki_agent_client_types::AgentInterfaceState::default()}));
    }).unwrap();
    runtime.shutdown(Duration::from_secs(5)).unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_takeover_replays_the_batch_after_the_snapshot_and_merges_live_notifications() {
    let (remote, peer, events) = connected().await;
    let opening = remote.opening(1);
    peer.notify(40);
    peer.notify(43);
    peer.notify(42);
    // A second session continues to flow while the first waits for resume.
    let mut other = event(1);
    other["sessionId"] = json!(2);
    peer.send(
        json!({"jsonrpc":"2.0","method":method::METHOD_SESSION_EVENT,
        "params":{"sessionId":2,"event":other}}),
    );
    let AppEvent::Agent(other) = next(&events) else {
        panic!("expected the unrelated notification")
    };
    assert_eq!(other.session_id, remote.local_id(2));
    opening.resume(
        41,
        json!({"events":[event(40),event(41),event(42)],"nextSequence":43}),
    );
    peer.notify(42);
    peer.notify(44);
    for sequence in 41..=44 {
        let AppEvent::Agent(row) = next(&events) else {
            panic!("expected a session event")
        };
        assert_eq!(row.session_id, remote.local_id(1));
        assert_eq!(row.sequence.value(), sequence);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_gap_in_a_takeover_is_read_from_the_snapshot_and_truncation_reloads() {
    let (remote, mut peer, events) = connected().await;
    let opening = remote.opening(1);
    opening.resume(8, json!({"events":[],"nextSequence":11}));
    let req = peer.receive().await;
    assert_eq!(req["method"], method::METHOD_SESSION_EVENTS);
    assert_eq!(req["params"]["fromSequence"], 7);
    peer.send(json!({"jsonrpc":"2.0","id":req["id"],"result":{
        "events":[],"nextSequence":11,"oldestAvailableSequence":11,"truncated":true}}));
    let AppEvent::AgentReply(AgentReply::ReloadSession(session)) = next(&events) else {
        panic!("expected a reload")
    };
    assert_eq!(session, remote.local_id(1));
    let cancelled = remote.opening(1);
    peer.notify(11);
    drop(cancelled);
    let AppEvent::Agent(event) = next(&events) else {
        panic!("expected the buffered notification")
    };
    assert_eq!(event.sequence.value(), 11);
}
