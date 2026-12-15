use super::*;
use hanafubuki_agent_kernel::{AgentMessageId, AgentService, AgentTurnPhase};

fn open_peer(paths: &AgentHistoryPaths) -> (BackgroundWorkerGroup, Arc<FileAgentHistoryStore>) {
    let workers = BackgroundWorkerGroup::default();
    let store = FileAgentHistoryStore::open(paths.clone(), workers.clone()).unwrap();
    (workers, Arc::new(store))
}

fn stop_store(store: &FileAgentHistoryStore, workers: &BackgroundWorkerGroup) {
    let deadline = Instant::now() + Duration::from_secs(5);
    let errors = store.shutdown(deadline);
    assert!(errors.is_empty(), "{errors:?}");
    let diagnostics = workers.shutdown(deadline);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}

/// The recovery pass claims a session before it loads it. A session it then
/// had to quarantine is never loaded, so the claim is given back: otherwise
/// every other Agent would be refused it until this process exited, which is
/// what a session quarantined for an oversized snapshot did.
#[test]
fn a_released_claim_lets_another_store_open_the_session() {
    let (_temporary, paths, workers, store) = open_store();
    let session_id = store.allocate_session_id().unwrap();
    store
        .create_session(AgentConversationCommit {
            measurements: Vec::new(),
            runtime: runtime(session_id, 0, 2),
            history_mutations: vec![AgentHistoryMutation::AppendItem {
                item: item(1, 0, "claimed"),
            }],
        })
        .unwrap();
    store.shutdown_session(session_id).unwrap();

    store.claim_session(session_id).unwrap();
    let other_workers = BackgroundWorkerGroup::default();
    let other = FileAgentHistoryStore::open(paths.clone(), other_workers.clone()).unwrap();
    let (view, held) = other.observe_runtime(session_id).unwrap();
    assert!(held);
    assert_eq!(view.id, session_id);
    assert!(other
        .load_runtime_state(session_id)
        .unwrap_err()
        .to_string()
        .contains("in use by another Agent"));

    store.release_session_claim(session_id);
    assert_eq!(other.load_runtime_state(session_id).unwrap().id, session_id);
    assert!(!other.observe_runtime(session_id).unwrap().1);
    // Reading either projection must not start or retain another writer.
    assert!(store.claim_session(session_id).unwrap());
    store.release_session_claim(session_id);
    assert!(other
        .shutdown(Instant::now() + Duration::from_secs(2))
        .is_empty());
    assert!(store
        .shutdown(Instant::now() + Duration::from_secs(2))
        .is_empty());
    assert!(workers
        .shutdown(Instant::now() + Duration::from_secs(2))
        .is_empty());
    assert!(other_workers
        .shutdown(Instant::now() + Duration::from_secs(2))
        .is_empty());
}

fn exited_terminal(session_id: AgentSessionId) -> AgentConversationCommit {
    use hanafubuki_agent_kernel::{
        AgentActivityAction, AgentActivityId, AgentActivityKind, AgentActivityPhase,
        AgentActivityPresentation, AgentActivitySnapshot, AgentExecutionActivityRef,
        AgentExecutionProgressStatus,
    };
    let mut state = terminal_runtime(session_id, 0, 4);
    let message_id = AgentMessageId::new(1);
    state.next_message_id = 2;
    let turn = state.turn.as_mut().unwrap();
    turn.final_answer_message_id = Some(message_id);
    let mut request = item(2, 0, "Run the command.");
    request.turn_id = Some(turn.id);
    let mut answer = item(3, 0, "");
    answer.source_session_id = session_id;
    answer.turn_id = Some(turn.id);
    answer.content = ConversationItem::AssistantMessage {
        message_id,
        text: "Finished.".into(),
        model_text: None,
        phase: None,
        proposed_plan: None,
        sampling_step: 1,
        memory_citations: vec![],
    };
    state.activities.push(AgentActivitySnapshot {
        id: AgentActivityId::new(1),
        call_id: None,
        revision: 2,
        kind: AgentActivityKind::Execution,
        phase: AgentActivityPhase::Running,
        presentation: AgentActivityPresentation::new(
            AgentActivityAction::fixed("exec_command"),
            None,
        ),
        attempt: None,
        started_at: state.created_at,
        updated_at: state.updated_at,
        finished_at: None,
        execution: Some(AgentExecutionActivityRef {
            execution_id: 126,
            generation: 1,
            initiating_call_id: Some("call-126".into()),
            status: AgentExecutionProgressStatus::Exited,
            exit_code: Some(0),
        }),
        output: None,
    });
    AgentConversationCommit {
        measurements: Vec::new(),
        runtime: state,
        history_mutations: vec![turn_start(1, 1), request, answer]
            .into_iter()
            .map(|item| AgentHistoryMutation::AppendItem { item })
            .collect(),
    }
}

#[test]
fn simultaneous_resumes_settle_a_session_skipped_during_startup_once() {
    use hanafubuki_agent_kernel::{AgentActivityPhase, AgentExecutionProgressStatus};
    let (_dir, paths, workers, old) = open_store();
    let id = old.allocate_session_id().unwrap();
    old.create_session(exited_terminal(id)).unwrap();
    let (next_workers, next) = open_peer(&paths);
    let service =
        AgentService::without_default_model_with_history_store(Default::default(), next.clone());
    assert_eq!(service.recover_sessions().unwrap().restored, 0);
    assert!(service
        .activate_session(id)
        .unwrap_err()
        .to_string()
        .contains("in use by another Agent"));
    assert!(old.load_runtime_state(id).unwrap().needs_recovery());
    stop_store(&old, &workers);

    let barrier = std::sync::Barrier::new(2);
    std::thread::scope(|scope| {
        for _ in 0..2 {
            scope.spawn(|| {
                barrier.wait();
                service.activate_session(id).unwrap();
                let snapshot = service.snapshot(id).unwrap();
                assert_eq!(snapshot.revision, AgentRevision::new(1));
                let turn = snapshot.turn.unwrap();
                assert_eq!(turn.phase, AgentTurnPhase::Completed);
                assert_eq!(turn.final_answer_message_id, Some(AgentMessageId::new(1)));
                assert!(snapshot.active_activities.is_empty());
                let activity = &snapshot.recent_activities[0];
                assert_eq!(activity.phase, AgentActivityPhase::Interrupted);
                let execution = activity.execution.as_ref().unwrap();
                assert_eq!(execution.status, AgentExecutionProgressStatus::Exited);
                assert_eq!(execution.exit_code, Some(0));
            });
        }
    });
    let (reader_workers, reader) = open_peer(&paths);
    assert!(reader.load_runtime_state(id).is_err());
    assert!(!next.load_runtime_state(id).unwrap().needs_recovery());
    assert!(next.load_recovery_candidates().unwrap().is_empty());
    let path = next.lookup_rollout_path(id).unwrap().unwrap();
    let length = fs::metadata(&path).unwrap().len();
    service.activate_session(id).unwrap();
    stop_store(&next, &next_workers);
    let reopened =
        AgentService::without_default_model_with_history_store(Default::default(), reader.clone());
    reopened.activate_session(id).unwrap();
    assert_eq!(
        reopened.snapshot(id).unwrap().revision,
        AgentRevision::new(1)
    );
    assert_eq!(fs::metadata(path).unwrap().len(), length);
    stop_store(&reader, &reader_workers);
}

#[test]
fn failed_activation_returns_only_its_own_claim() {
    let (_dir, paths, workers, store) = open_store();
    let id = store.allocate_session_id().unwrap();
    let mut broken = exited_terminal(id);
    broken.runtime.activities[0].finished_at = Some(broken.runtime.updated_at);
    store.create_session(broken).unwrap();
    stop_store(&store, &workers);
    let (next_workers, next) = open_peer(&paths);
    let (reader_workers, reader) = open_peer(&paths);
    let service =
        AgentService::without_default_model_with_history_store(Default::default(), next.clone());
    // The facade looks up the Provider before it asks the kernel to activate.
    service.recovered_session_config(id).unwrap();
    assert!(service
        .activate_session(id)
        .unwrap_err()
        .to_string()
        .contains("terminal timestamps"));
    assert!(!service.is_session_loaded(id));
    assert!(reader.load_runtime_state(id).unwrap().needs_recovery());

    next.claim_session(id).unwrap();
    assert!(service.activate_session(id).is_err());
    assert!(reader.load_runtime_state(id).is_err());
    stop_store(&next, &next_workers);
    stop_store(&reader, &reader_workers);
}

#[test]
fn a_failed_recovery_append_leaves_the_session_for_the_next_writer() {
    let (_dir, paths, workers, original) = open_store();
    let id = original.allocate_session_id().unwrap();
    original.create_session(exited_terminal(id)).unwrap();
    stop_store(&original, &workers);
    let (other_workers, failing) = open_peer(&paths);
    let service =
        AgentService::without_default_model_with_history_store(Default::default(), failing.clone());
    failing.test_panic_next_append();
    assert!(service.activate_session(id).is_err());
    assert!(!service.is_session_loaded(id));
    let diagnostics = other_workers.shutdown(Instant::now() + Duration::from_secs(5));
    assert!(diagnostics.iter().any(|diagnostic| diagnostic
        .message
        .contains("injected Agent history writer panic")));

    let (retry_workers, reader) = open_peer(&paths);
    let state = reader.load_runtime_state(id).unwrap();
    assert_eq!(state.revision, AgentRevision::new(0));
    assert!(state.needs_recovery());
    let retry =
        AgentService::without_default_model_with_history_store(Default::default(), reader.clone());
    retry.activate_session(id).unwrap();
    assert_eq!(retry.snapshot(id).unwrap().revision, AgentRevision::new(1));
    assert!(failing
        .shutdown(Instant::now() + Duration::from_secs(5))
        .is_empty());
    stop_store(&reader, &retry_workers);
}
