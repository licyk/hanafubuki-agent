use super::*;
use crate::app_event::AppEventSender;
use hanafubuki_agent_app_server_client::{CarrierMessage, RemoteAgentService};
use hanafubuki_agent_app_server_protocol::{error::PROTOCOL_VERSION, method};
use serde_json::{json, Value};
use std::time::Duration;
use tokio::sync::mpsc::unbounded_channel;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn out_of_order_live_notifications_deliver_the_journal_once_in_commit_order() {
    let remote = Arc::new(Remote::new(Arc::new(RemoteAgentService::rejecting(
        Default::default(),
        Default::default(),
    ))));
    let (to_client, incoming) = unbounded_channel();
    let (outgoing, mut from_client) = unbounded_channel::<CarrierMessage>();
    let send = |frame: Value| {
        to_client
            .send(CarrierMessage::text(format!("{frame}\n")))
            .unwrap()
    };
    let receive =
        |frame: CarrierMessage| serde_json::from_str::<Value>(frame.to_text().unwrap()).unwrap();
    let handshake = async {
        let request = receive(from_client.recv().await.unwrap());
        send(json!({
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
    let (ui, events) = std::sync::mpsc::channel();
    remote
        .start_events(AppEventSender::new(ui), &tokio::runtime::Handle::current())
        .unwrap();

    let event = |sequence: u64| {
        json!({
            "sessionId": 1, "turnId": 1, "generation": 1, "sequence": sequence,
            "kind": {"type": "sampling_started", "step": sequence},
        })
    };
    let notify = |sequence| {
        send(json!({
            "jsonrpc": "2.0",
            "method": method::METHOD_SESSION_EVENT,
            "params": {"sessionId": 1, "event": event(sequence)},
        }))
    };

    notify(39);
    notify(41);
    notify(40);
    let request = receive(
        tokio::time::timeout(Duration::from_secs(5), from_client.recv())
            .await
            .expect("the gap should trigger a journal read")
            .unwrap(),
    );
    assert_eq!(request["method"], method::METHOD_SESSION_EVENTS);
    assert_eq!(request["params"], json!({"sessionId":1,"fromSequence":39}));
    send(json!({
        "jsonrpc": "2.0",
        "id": request["id"],
        "result": {
            "events": [event(40), event(41)],
            "oldestAvailableSequence": 1,
            "nextSequence": 42,
            "truncated": false,
        }
    }));
    notify(42);

    let local = remote.local_id(1);
    for expected in 39..=42 {
        let AppEvent::Peer(_, message) = events.recv_timeout(Duration::from_secs(5)).unwrap()
        else {
            panic!("expected the peer's event");
        };
        let AppEvent::Agent(event) = *message else {
            panic!("expected a session event")
        };
        assert_eq!(event.session_id, local);
        assert_eq!(event.sequence.value(), expected);
    }
}
