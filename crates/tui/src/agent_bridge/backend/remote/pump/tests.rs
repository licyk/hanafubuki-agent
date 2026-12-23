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
async fn a_catalog_change_does_not_hold_up_following_session_events() {
    let (_remote, peer, events) = connected().await;
    peer.send(json!({
        "jsonrpc": "2.0",
        "method": method::METHOD_EXTENSIONS_CHANGED,
        "params": {},
    }));
    peer.notify(1);
    tokio::task::block_in_place(|| {
        assert!(matches!(next(&events), AppEvent::ExtensionsChanged));
        assert!(matches!(next(&events), AppEvent::Agent(event) if event.sequence.value() == 1));
    });
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn out_of_order_live_notifications_deliver_the_journal_once_in_commit_order() {
    let (remote, mut peer, events) = connected().await;
    // The session this interface follows: one it resumed.
    remote.service.drive(1);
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

/// A sub-agent's session is never resumed by this interface; its events are
/// sparse (a start and an end), with journal sequences skipped in between.
/// That is no gap to fill: the pump hands its events on and never asks the
/// peer for `session/events` (which the peer refuses an unsubscribed session).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_subagents_sparse_events_do_not_ask_the_peer_for_the_journal() {
    let (remote, mut peer, events) = connected().await;
    remote.service.drive(1);
    // A sub-agent's session, followed through the session this interface
    // resumed rather than resumed itself: its start is sequence 1 and its
    // end skips the journal to sequence 30, the way a sub-agent's sparse
    // forward is.
    let notify = |session: u64, sequence: u64| {
        peer.send(json!({
            "jsonrpc": "2.0",
            "method": method::METHOD_SESSION_EVENT,
            "params": {"sessionId": session, "event": {
                "sessionId": session, "turnId": 1, "generation": 1, "sequence": sequence,
                "kind": {"type": "sampling_started", "step": sequence},
            }},
        }));
    };
    notify(2, 1);
    let AppEvent::Agent(started) = next(&events) else {
        panic!("expected the start event");
    };
    assert_eq!(started.session_id, remote.local_id(2));
    assert_eq!(started.sequence.value(), 1);
    notify(2, 30);
    let AppEvent::Agent(ended) = next(&events) else {
        panic!("expected the end event");
    };
    assert_eq!(ended.session_id, remote.local_id(2));
    assert_eq!(ended.sequence.value(), 30);
    // The gap is no gap: no `session/events` request was sent for session 2.
    assert!(
        tokio::time::timeout(Duration::from_millis(100), peer.receive())
            .await
            .is_err()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_replacement_daemon_reuses_the_session_id_but_starts_a_fresh_journal() {
    let (remote, old, events) = connected().await;
    old.notify(42);
    let AppEvent::Agent(previous) = next(&events) else {
        panic!("expected an event from the old daemon");
    };
    drop(old);
    let mut offline = false;
    loop {
        let event = next(&events);
        if matches!(event, AppEvent::ExtensionsOffline) {
            offline = true;
        }
        if matches!(event, AppEvent::AgentReply(AgentReply::ConnectionLost)) {
            break;
        }
    }
    assert!(
        offline,
        "a dropped connection says the extensions are offline"
    );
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

impl Peer {
    fn answer(&self, request: &Value, result: Value) {
        self.send(json!({"jsonrpc": "2.0", "id": request["id"], "result": result}));
    }

    fn fail(&self, request: &Value, message: &str) {
        self.send(json!({"jsonrpc": "2.0", "id": request["id"], "error": {"code":-32603,"message":message}}));
    }

    async fn next_write(&mut self) -> Value {
        loop {
            let request = self.receive().await;
            match request["method"].as_str().unwrap() {
                method::METHOD_SESSION_CREATE
                | method::METHOD_SESSION_SET_PERMISSION_MODE
                | method::METHOD_SESSION_SET_SANDBOX_MODE
                | method::METHOD_INPUT_SUBMIT => return request,
                method::METHOD_SESSION_SNAPSHOT => panic!("a new session needs no extra snapshot"),
                _ => {} // Keep status and defaults pending until the message is sent.
            }
        }
    }
}

#[test]
fn first_message_waits_for_both_modes_and_a_failed_setup_reuses_the_created_session() {
    use crate::agent_bridge::{AgentBridge, TurnEnd, TurnUpdate};
    use crate::app_event::Op;
    use crate::UserMessage;
    use hanafubuki_agent_foundation::agent_settings::{AgentPermissionMode, AgentSandboxMode};

    let runtime = hanafubuki_agent_runtime::ContainedRuntime::start("creation-test").unwrap();
    let io = runtime.clone();
    runtime.block_on(async move {
        let (remote, mut peer, _sink) = connected().await;
        let (tx, events) = std::sync::mpsc::channel();
        let mut bridge =
            AgentBridge::with_backend(io, None, None, AppEventSender::new(tx), remote.clone());
        bridge.pending_permissions = (Some(AgentPermissionMode::Manual), Some(AgentSandboxMode::ReadOnly));
        let original = UserMessage::from_text("first message");
        assert!(bridge.submit(Op::UserInput(original.clone())).is_none());
        let create = peer.receive().await;
        assert_eq!(create["method"], method::METHOD_SESSION_CREATE);
        peer.answer(&create, json!({"sessionId": 29, "mode":"default"}));
        for retry in [false, true] {
            let sandbox = peer.next_write().await;
            assert_eq!(sandbox["method"], method::METHOD_SESSION_SET_SANDBOX_MODE);
            assert_eq!(sandbox["params"]["sessionId"],29);
            peer.answer(&sandbox,json!({}));
            let permission = peer.next_write().await;
            assert_eq!(permission["method"], method::METHOD_SESSION_SET_PERMISSION_MODE);
            assert_eq!(permission["params"]["sessionId"],29);
            assert!(matches!(bridge.creating.as_deref(),Some([Op::UserInput(message)]) if message==&original));
            if retry {
                peer.answer(&permission,json!({}));
            } else {
                peer.fail(&permission,"permission denied");
            }
            let AppEvent::AgentReply(reply) = tokio::task::block_in_place(|| next(&events)) else { panic!("creation reply") };
            let update = bridge.reply(reply);
            assert_eq!(bridge.session_id(),Some(remote.local_id(29)));
            if retry {
                assert!(update.is_none());
            } else {
                let Some(TurnUpdate::Ended(TurnEnd::NotStarted{error, draft})) = update else {panic!("restore the draft")};
                assert!(error.contains("Session 29") && error.contains("permission denied"));
                assert_eq!(draft, original);
                bridge.submit(Op::UserInput(draft));
            }
        }
        let message = peer.next_write().await;
        assert_eq!(message["method"],method::METHOD_INPUT_SUBMIT);
        assert_eq!(message["params"]["sessionId"],29);
        assert_eq!(message["params"]["waitForAdmission"],true);
        assert!(message["params"].to_string().contains("first message"));
        assert!(bridge.creating.is_none());
    }).unwrap();
    runtime.shutdown(Duration::from_secs(5)).unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_missing_admission_reply_reads_by_original_id_and_only_releases_definite_receipts() {
    use crate::UserMessage;
    for state in ["started", "failed", "submitting", "missing"] {
        let (remote, mut peer, _events) = connected().await;
        let session = remote.local_id(13);
        let operation = uuid::Uuid::new_v4();
        let shell = state == "failed";
        let waiting = tokio::spawn(async move {
            remote
                .admit_message(session, operation, UserMessage::from_text("hello"), shell)
                .await
        });
        let request = peer.receive().await;
        assert_eq!(request["method"], method::METHOD_INPUT_SUBMIT);
        let params = &request["params"];
        assert_eq!(params["sessionId"], 13);
        assert_eq!(params["operationId"], operation.to_string());
        assert_eq!(params["waitForAdmission"], true);
        assert_eq!(params["whenIdle"], false);
        peer.fail(&request, "admission response lost");
        let list = peer.receive().await;
        assert_eq!(list["method"], method::METHOD_INPUT_LIST);
        assert_eq!(list["params"], json!({"sessionId":13}));
        let mut rows =
            vec![json!({"id":"other","state":{"state":"failed","message":"other input"}})];
        if state != "missing" {
            rows.push(json!({"id":operation,"state":{
                "state":state,"turn":{"sessionId":13,"turnId":7,"generation":1},"message":"input rejected"
            }}));
        }
        peer.answer(&list, json!(rows));
        if matches!(state, "started" | "failed") {
            let release = peer.receive().await;
            assert_eq!(release["method"], method::METHOD_INPUT_RELEASE);
            assert_eq!(release["params"]["sessionId"], 13);
            assert_eq!(release["params"]["operationId"], operation.to_string());
            assert_eq!(release["params"]["queuedOnly"], false);
            peer.answer(&release, json!({}));
        }
        let result = tokio::time::timeout(Duration::from_secs(5), waiting)
            .await
            .unwrap()
            .unwrap();
        match state {
            "started" => {
                let turn = result.unwrap();
                assert_eq!(turn.session_id, session);
                assert_eq!(turn.turn_id.value(), 7);
            }
            "failed" => assert!(result.unwrap_err().contains("input rejected")),
            _ => assert!(result.unwrap_err().contains("Check the session")),
        }
        assert!(peer.from_client.try_recv().is_err());
    }
}

#[test]
fn disconnected_admission_keeps_the_original_draft_and_does_not_resend_on_reconnect() {
    use crate::agent_bridge::{AgentBridge, TurnEnd, TurnUpdate};
    use crate::app_event::Op;
    let runtime = hanafubuki_agent_runtime::ContainedRuntime::start("admission-test").unwrap();
    let io = runtime.clone();
    runtime
        .block_on(async move {
            let (remote, mut peer, _events) = connected().await;
            let (tx, events) = std::sync::mpsc::channel();
            let mut bridge =
                AgentBridge::with_backend(io, None, None, AppEventSender::new(tx), remote.clone());
            let session = remote.local_id(3);
            bridge.session_id = Some(session);
            let original = crate::UserMessage::from_text("keep this message");
            bridge.submit(Op::UserInput(original.clone()));
            let request = peer.receive().await;
            assert_eq!(request["method"], method::METHOD_INPUT_SUBMIT);
            drop(peer);
            bridge.reply(AgentReply::ConnectionLost);
            let AppEvent::AgentReply(reply) = tokio::task::block_in_place(|| next(&events)) else {
                panic!("admission reply")
            };
            let Some(TurnUpdate::Ended(TurnEnd::NotStarted { error, draft })) = bridge.reply(reply)
            else {
                panic!("return draft")
            };
            assert_eq!(draft, original);
            assert!(error.contains(request["params"]["operationId"].as_str().unwrap()));
            assert!(error.contains("Check the session"));
            let mut replacement = Peer::connect(&remote).await;
            bridge.read_inputs(session);
            let request = replacement.receive().await;
            assert_eq!(request["method"], method::METHOD_INPUT_LIST);
            replacement.answer(&request, json!([]));
            let AppEvent::AgentReply(reply) = tokio::task::block_in_place(|| next(&events)) else {
                panic!("receipts")
            };
            assert!(matches!(
                bridge.reply(reply),
                Some(TurnUpdate::ServerInputs(_))
            ));
            assert!(replacement.from_client.try_recv().is_err());
        })
        .unwrap();
    runtime.shutdown(Duration::from_secs(5)).unwrap();
}

#[test]
fn a_lost_launch_write_reads_the_current_version_without_repeating_the_write() {
    use crate::agent_bridge::AgentBridge;
    use crate::interface::TuiResume;
    use hanafubuki_agent_session_types::AgentSessionId;
    use hanafubuki_agent_settings_types::{AgentResumeCwd, AgentTuiPreferences};

    let runtime = hanafubuki_agent_runtime::ContainedRuntime::start("resume-version").unwrap();
    let io = runtime.clone();
    runtime
        .block_on(async move {
            let (remote, mut peer, _sink) = connected().await;
            let (tx, _events) = std::sync::mpsc::channel();
            let mut bridge = AgentBridge::with_backend(
                io,
                Some("second".into()),
                None,
                AppEventSender::new(tx),
                remote,
            );
            bridge.launch_instructions = Some("prompt.md".into());
            let entry = TuiResume::Session(AgentSessionId::new(7));
            let mut preparing = tokio::spawn(bridge.prepare(Some(entry), |_, _| {}));
            let prefs = AgentTuiPreferences {
                resume_cwd: Some(AgentResumeCwd::Current),
                ..Default::default()
            };
            let window = Uuid::new_v4();
            let snapshot = |revision| {
                json!({
                    "id": 7, "generation": 1, "revision": revision, "nextEventSequence": 1,
                    "providerId": "fixture", "providerProtocol": "responses", "model": "first",
                    "mode": "default", "lifecycle": "available", "activeActivities": [],
                    "recentActivities": [], "inputCapabilities": {"imageInput": true},
                    "memoryContribution": {"mode": "disabled", "revision": 0},
                    "contextWindow": {"windowNumber": 0, "firstWindowId": window,
                        "windowId": window, "newContextRequested": false}
                })
            };
            let mut writes = Vec::new();
            loop {
                let req = tokio::select! {
                    req = peer.receive() => req,
                    result = &mut preparing => panic!("unexpected startup result: {:?}", result.unwrap().err()),
                };
                let result = match req["method"].as_str().unwrap() {
                    method::METHOD_INTERFACE_STATE => continue,
                    method::METHOD_SESSION_RESUME => json!({
                        "snapshot": snapshot(3), "events": [], "nextSequence": 1,
                        "hasModel": true
                    }),
                    method::METHOD_FS_ROOTS => json!({"roots":["/peer"]}),
                    method::METHOD_TUI_PREFERENCES => json!(prefs),
                    method::METHOD_HISTORY_PRESENTED_PAGE | method::METHOD_HISTORY_TRANSCRIPT => {
                        json!({"items":[], "olderCursor":null, "throughRevision":3})
                    }
                    method::METHOD_SESSION_INSTRUCTIONS => {
                        writes.push(req["params"]["expected"]["revision"].clone());
                        snapshot(4)
                    }
                    method::METHOD_SESSION_SET_MODEL => {
                        writes.push(req["params"]["expected"]["revision"].clone());
                        peer.fail(&req, "stale agent session revision");
                        continue;
                    }
                    method::METHOD_SESSION_SNAPSHOT => {
                        assert_eq!(req["params"]["sessionId"], 7);
                        peer.answer(&req, snapshot(5));
                        break;
                    }
                    other => panic!("unexpected method {other}"),
                };
                peer.answer(&req, result);
            }
            assert_eq!(writes, [3, 4]);
            let error = preparing.await.unwrap().err().expect("launch stops");
            assert!(error.contains("stale agent session revision"), "{error}");
            assert!(error.contains("generation 1, revision 5"), "{error}");
        })
        .unwrap();
    runtime.shutdown(Duration::from_secs(5)).unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn queued_and_recovered_turns_use_the_same_local_identity_as_live_events() {
    use crate::agent_bridge::backend::InputBackend;
    use hanafubuki_agent_client_types::AgentInputState;
    let (remote, mut peer, _events) = connected().await;
    let session = remote.local_id(93);
    let check = remote.clone();
    let waiting = tokio::spawn(async move {
        let received = check
            .submit_input(
                session,
                "queued".into(),
                crate::UserMessage::shell("pwd"),
                true,
                true,
            )
            .await
            .unwrap();
        let rows = check.input_receipts(session).await.unwrap();
        (received, rows)
    });
    let row = json!({"id":"queued","state":{"state":"started","turn":{"sessionId":93,"turnId":1,"generation":1}}});
    let request = peer.receive().await;
    assert_eq!(request["params"]["whenIdle"], true);
    peer.answer(&request, row.clone());
    let list = peer.receive().await;
    peer.answer(&list, json!([row]));
    let (received, rows) = waiting.await.unwrap();
    for entry in std::iter::once(received).chain(rows) {
        let AgentInputState::Started { turn } = entry.state else {
            panic!("start")
        };
        assert_eq!(turn.session_id, session);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn losing_session_control_notifies_the_local_session_owner() {
    let (remote, peer, events) = connected().await;
    peer.send(json!({"jsonrpc":"2.0","method":method::METHOD_SESSION_CONTROL_LOST,"params":{"sessionId":17}}));
    let expected = remote.local_id(17);
    tokio::task::block_in_place(|| {
        assert!(
            matches!(next(&events),AppEvent::AgentReply(AgentReply::SessionControl { session_id, can_write: false }) if session_id == expected)
        );
    });
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn settings_and_interface_notifications_carry_their_revision() {
    let (_remote, peer, events) = connected().await;
    // A peer that sends no revision is treated as one that must be read.
    peer.send(json!({
        "jsonrpc": "2.0",
        "method": method::METHOD_SETTINGS_CHANGED,
        "params": {},
    }));
    // Note: the pump's AppEventSender coalesces repeated notices until the
    // loop takes them, so each wait is drained by a fresh `connected` setup
    // over a single notice below.
    tokio::task::block_in_place(|| {
        assert!(matches!(
            next(&events),
            AppEvent::SettingsChanged { revision: 0 }
        ));
    });
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn settings_and_interface_notifications_keep_their_revisions_when_queued_together() {
    let (_remote, peer, events) = connected().await;
    peer.send(json!({
        "jsonrpc": "2.0",
        "method": method::METHOD_SETTINGS_CHANGED,
        "params": {"revision": 42},
    }));
    peer.send(json!({
        "jsonrpc": "2.0",
        "method": method::METHOD_INTERFACE_CHANGED,
        "params": {"revision": 9},
    }));
    tokio::task::block_in_place(|| {
        assert!(matches!(
            next(&events),
            AppEvent::SettingsChanged { revision: 42 }
        ));
        assert!(matches!(
            next(&events),
            AppEvent::InterfaceChanged { revision: 9 }
        ));
    });
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_control_change_says_whether_this_connection_may_write() {
    let (remote, peer, events) = connected().await;
    let expected = remote.local_id(17);
    peer.send(json!({"jsonrpc":"2.0","method":method::METHOD_SESSION_CONTROL_CHANGED,"params":{"sessionId":17,"mode":"exclusive","canWrite":false}}));
    tokio::task::block_in_place(|| {
        assert!(
            matches!(next(&events),AppEvent::AgentReply(AgentReply::SessionControl { session_id, can_write: false }) if session_id == expected)
        );
    });
    peer.send(json!({"jsonrpc":"2.0","method":method::METHOD_SESSION_CONTROL_CHANGED,"params":{"sessionId":17,"mode":"shared","canWrite":true}}));
    tokio::task::block_in_place(|| {
        assert!(
            matches!(next(&events),AppEvent::AgentReply(AgentReply::SessionControl { session_id, can_write: true }) if session_id == expected)
        );
    });
}

#[test]
fn a_list_snapshot_cannot_remove_a_receipt_delivered_while_reattaching() {
    use crate::agent_bridge::{AgentBridge, TurnUpdate};
    let runtime = hanafubuki_agent_runtime::ContainedRuntime::start("receipt-race").unwrap();
    let io = runtime.clone();
    runtime
        .block_on(async move {
            let (remote, mut peer, updates) = connected().await;
            let (tx, replies) = std::sync::mpsc::channel();
            let mut bridge =
                AgentBridge::with_backend(io, None, None, AppEventSender::new(tx), remote.clone());
            let session = remote.local_id(93);
            bridge.session_id = Some(session);
            bridge.read_inputs(session);
            let stale = peer.receive().await;
            assert_eq!(stale["method"], method::METHOD_INPUT_LIST);
            let row = json!({
                "id": "queued",
                "state": {"state": "queued"},
                "draft": {"text": "echo once", "images": [], "shell": true}
            });
            peer.send(json!({
                "jsonrpc": "2.0",
                "method": method::METHOD_INPUT_CHANGED,
                "params": {"sessionId": 93, "receipt": row}
            }));
            let AppEvent::AgentReply(update) = tokio::task::block_in_place(|| next(&updates))
            else {
                panic!("input change")
            };
            let Some(TurnUpdate::InputProgress(queued)) = bridge.reply(update) else {
                panic!("new queued input")
            };
            assert_eq!(queued.id, "queued");
            peer.answer(&stale, json!([]));
            let read = move || {
                let AppEvent::AgentReply(reply) = tokio::task::block_in_place(|| next(&replies))
                else {
                    panic!("receipt snapshot")
                };
                reply
            };
            assert!(
                bridge.reply(read()).is_none(),
                "stale snapshot would erase the newly queued input"
            );
            let current = peer.receive().await;
            assert_eq!(current["method"], method::METHOD_INPUT_LIST);
            peer.answer(&current, json!([row]));
            let Some(TurnUpdate::ServerInputs(Ok(rows))) = bridge.reply(read()) else {
                panic!("refreshed receipts")
            };
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].id, "queued");
            assert!(peer.from_client.try_recv().is_err());
        })
        .unwrap();
    runtime.shutdown(Duration::from_secs(5)).unwrap();
}
