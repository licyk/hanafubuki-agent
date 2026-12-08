use super::*;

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
    assert!(other
        .load_runtime_state(session_id)
        .unwrap_err()
        .to_string()
        .contains("in use by another Agent"));

    store.release_session_claim(session_id);
    assert_eq!(other.load_runtime_state(session_id).unwrap().id, session_id);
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
