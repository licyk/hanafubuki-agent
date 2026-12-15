//! The wake queue is persisted with the session's runtime: it survives a
//! reopen (the agent's tests deliver it after one), and an event that does
//! not decode is dropped without the rest or the session.

use hanafubuki_agent_kernel::{
    AgentSubagentWake, AgentWakePolicy, AgentWakeQueued, AgentWakeSource,
    PersistedAgentRuntimeState,
};

use super::*;

fn lost(id: u64) -> AgentWakeSource {
    AgentWakeSource::Subagent {
        session_id: AgentSessionId::new(id),
        name: format!("agent_{id}"),
        event: AgentSubagentWake::Lost,
    }
}

fn answering(answer: &str) -> Arc<ScriptedPersistenceModel> {
    Arc::new(ScriptedPersistenceModel {
        responses: Mutex::new(VecDeque::from([final_answer_events(answer)
            .into_iter()
            .collect::<Vec<_>>()])),
        requests: AtomicUsize::new(0),
    })
}

#[tokio::test]
async fn a_shutdown_loss_does_not_replace_a_durable_subagent_completion() {
    let store = Arc::new(EphemeralAgentHistoryStore::default());
    let service = AgentService::with_history_store(
        answering("unused"),
        AgentKernelRegistries::default(),
        store.clone(),
    );
    let session = service.create_session(text_session_config()).unwrap();
    let completed = AgentWakeSource::Subagent {
        session_id: AgentSessionId::new(41),
        name: "counter".into(),
        event: AgentSubagentWake::Completed {
            answer: Some("Twelve files.".into()),
            truncated: false,
        },
    };
    service
        .enqueue_wake_event(session.id, completed.clone())
        .await
        .unwrap();
    let before = store.load_runtime_state(session.id).unwrap().wake_queue;
    // Shutdown can capture the run as live while its already durable completion
    // is still returning to the task that clears that in-memory status.
    service
        .record_lost_background_work(session.id, vec![lost(41), lost(42)])
        .unwrap();
    drop(service);

    let reopened = AgentService::with_history_store(
        answering("unused"),
        AgentKernelRegistries::default(),
        store.clone(),
    );
    reopened.activate_session(session.id).unwrap();
    let queue = store.load_runtime_state(session.id).unwrap().wake_queue;
    assert_eq!(queue.len(), 2);
    assert_eq!(queue.events[0], before.events[0]);
    assert_eq!(queue.events[0].source, completed);
    assert_eq!(queue.events[1].source, lost(42));
    assert_eq!(queue.last_sequence, before.last_sequence + 1);
}

#[tokio::test]
async fn the_queue_survives_a_reopen() {
    let store = Arc::new(EphemeralAgentHistoryStore::default());
    let service = AgentService::with_history_store(
        answering("unused"),
        AgentKernelRegistries::default(),
        store.clone(),
    );
    let session = service.create_session(text_session_config()).unwrap();
    service
        .set_session_wake_policy(session.id, AgentWakePolicy::On)
        .await
        .unwrap();
    for id in [41, 42] {
        assert_eq!(
            service.enqueue_wake_event(session.id, lost(id)).await,
            Ok(AgentWakeQueued::Waiting)
        );
    }
    let persisted = store.load_runtime_state(session.id).unwrap();
    assert_eq!(persisted.wake_queue.len(), 2);
    // Queuing commits no revision.
    assert_eq!(persisted.revision, session.revision);
    drop(service);

    let reopened = AgentService::with_history_store(
        answering("read them"),
        AgentKernelRegistries::default(),
        store.clone(),
    );
    reopened.activate_session(session.id).unwrap();
    let snapshot = reopened.snapshot(session.id).unwrap();
    assert_eq!(snapshot.pending_wake_events, 2);
    // The policy is given again at each activation.
    assert_eq!(snapshot.wake_policy, AgentWakePolicy::Off);
    let queue = store.load_runtime_state(session.id).unwrap().wake_queue;
    assert_eq!(
        queue
            .events
            .into_iter()
            .map(|event| (event.sequence, event.source))
            .collect::<Vec<_>>(),
        vec![(1, lost(41)), (2, lost(42))]
    );
    // A new event continues the session's sequence.
    reopened
        .set_session_wake_policy(session.id, AgentWakePolicy::On)
        .await
        .unwrap();
    reopened
        .enqueue_wake_event(session.id, lost(43))
        .await
        .unwrap();
    let queue = store.load_runtime_state(session.id).unwrap().wake_queue;
    assert_eq!(queue.events.last().unwrap().sequence, 3);
}

/// A runtime record whose queue holds an event this build cannot read
/// (another kind, a field of the wrong type) loads with the rest.
#[test]
fn an_event_that_does_not_decode_is_dropped_and_the_session_recovers() {
    let store = Arc::new(EphemeralAgentHistoryStore::default());
    let service = AgentService::with_history_store(
        answering("unused"),
        AgentKernelRegistries::default(),
        store.clone(),
    );
    let session = service.create_session(text_session_config()).unwrap();
    drop(service);
    let mut runtime = serde_json::to_value(store.load_runtime_state(session.id).unwrap()).unwrap();
    runtime["revision"] = json!(session.revision.value() + 1);
    runtime["wakeQueue"] = json!({
        "events": [
            { "sequence": 1, "queuedAt": 5, "source": { "type": "web_hook" } },
            {
                "sequence": 2,
                "queuedAt": 5,
                "source": { "type": "subagent", "sessionId": 41, "name": "agent_41", "event": { "type": "lost" } },
            },
            { "sequence": 3, "queuedAt": "later", "source": { "type": "subagent" } },
        ],
        "lastSequence": 3,
    });
    let runtime: PersistedAgentRuntimeState = serde_json::from_value(runtime).unwrap();
    assert_eq!(runtime.wake_queue.len(), 1);
    store
        .append_commit(AgentConversationCommit {
            measurements: Vec::new(),
            runtime,
            history_mutations: Vec::new(),
        })
        .unwrap();

    let reopened = AgentService::with_history_store(
        answering("unused"),
        AgentKernelRegistries::default(),
        store,
    );
    reopened.activate_session(session.id).unwrap();
    assert_eq!(
        reopened.snapshot(session.id).unwrap().pending_wake_events,
        1
    );
}

fn message(operation: &str, text: &str) -> AgentWakeSource {
    AgentWakeSource::ThreadMessage {
        origin: hanafubuki_agent_kernel::AgentThreadOrigin {
            node_id: Some("ad01".into()),
            thread_id: AgentSessionId::new(37),
            turn_id: AgentTurnId::new(8),
            call_id: "call_id".into(),
            operation_id: operation.into(),
        },
        text: text.into(),
    }
}

#[tokio::test]
async fn thread_receipts_commit_with_queue_and_turn_and_survive_reopen() {
    use hanafubuki_agent_kernel::{AgentError, AgentWakeFilter};
    let store = Arc::new(RecordingHistoryStore::default());
    let new_service = || {
        AgentService::with_history_store(
            answering("Delivered."),
            AgentKernelRegistries::default(),
            store.clone(),
        )
    };
    let service = new_service();
    let id = service.create_session(text_session_config()).unwrap().id;
    let queue = || store.load_runtime_state(id).unwrap().wake_queue;
    let source = AgentSessionId::new(37);
    let node = Some("ad01");
    let mut updates = service.subscribe_session_changes(id);
    let send = || service.enqueue_wake_event(id, message("1", "Report\non A."));
    assert_eq!(send().await, Ok(AgentWakeQueued::Disabled));
    service
        .set_session_wake_policy(id, AgentWakePolicy::On)
        .await
        .unwrap();

    store.fail_next_append.store(true, Ordering::SeqCst);
    assert!(matches!(send().await, Err(AgentError::Persistence(_))));
    assert!(queue().is_unused());
    updates.borrow_and_update();
    let (a, b) = tokio::join!(send(), send());
    assert_eq!(a, Ok(AgentWakeQueued::Waiting));
    assert_eq!(b, a);
    assert!(updates.has_changed().unwrap());
    assert_eq!(queue().len(), 1);
    assert_eq!(
        queue().thread_receipt(node, source, "1").unwrap().turn_id,
        None
    );
    assert!(queue().thread_receipt(None, source, "1").is_none());
    assert!(matches!(
        service
            .enqueue_wake_event(id, message("1", "Changed"))
            .await,
        Err(AgentError::InvalidInput(_))
    ));
    service.enqueue_wake_event(id, lost(21)).await.unwrap();
    service
        .enqueue_wake_event(id, message("2", "Report\non A."))
        .await
        .unwrap();
    let taken = service
        .take_wake_events(id, AgentWakeFilter::SubagentStatuses)
        .await
        .unwrap();
    assert_eq!(taken.len(), 1);
    assert_eq!(taken[0].source, lost(21));
    assert_eq!(queue().len(), 2);
    store.fail_next_append.store(true, Ordering::SeqCst);
    assert!(matches!(
        service.start_turn(id, "continue").await,
        Err(AgentError::Persistence(_))
    ));
    let done = service.start_turn(id, "continue").await.unwrap();
    assert!(queue().is_empty());
    drop(service);

    let reopened = new_service();
    let activation = reopened.subscribe_session_changes(id);
    let view = reopened
        .observe_thread(
            id,
            Some(hanafubuki_agent_kernel::AgentThreadOperation {
                node_id: node,
                thread_id: source,
                operation_id: "2",
            }),
        )
        .unwrap();
    assert!(!view.loaded);
    assert_eq!(view.receipt.unwrap().turn_id, Some(done.turn_id));
    assert!(!reopened.is_session_loaded(id));
    reopened.activate_session(id).unwrap();
    assert!(activation.has_changed().unwrap());
    assert_eq!(
        reopened
            .enqueue_wake_event(id, message("1", "Report\non A."))
            .await,
        a
    );
    for op in ["1", "2"] {
        assert_eq!(
            queue().thread_receipt(node, source, op).unwrap().turn_id,
            Some(done.turn_id)
        );
    }
    let serialized = serde_json::to_string(&queue()).unwrap();
    assert!(!serialized.contains("Report"));
    assert_eq!(queue().last_sequence, 3);
    let mut value = serde_json::to_value(queue()).unwrap();
    value["receipts"]["broken"] = json!("invalid");
    assert_eq!(
        serde_json::from_value::<hanafubuki_agent_kernel::AgentWakeQueue>(value).unwrap(),
        queue()
    );
}
