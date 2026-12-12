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
