use super::*;

#[test]
fn a_fork_cuts_between_records_even_when_their_session_revisions_match() {
    let (_temporary, _paths, workers, store) = open_store();
    let parent = store.allocate_session_id().unwrap();
    let child = store.allocate_session_id().unwrap();
    let commit = |session, id, text| AgentConversationCommit {
        measurements: Vec::new(),
        runtime: runtime(session, 1, id + 1),
        history_mutations: vec![AgentHistoryMutation::AppendItem {
            item: item(id, 0, text),
        }],
    };
    store.create_session(commit(parent, 1, "visible")).unwrap();
    store.append_commit(commit(parent, 2, "hidden")).unwrap();
    let mut branch = commit(child, 2, "child");
    branch.runtime.forked_from_session_id = Some(parent);
    store
        .create_fork(
            parent,
            AgentHistoryForkPoint::ThroughItem(AgentHistoryItemId::new(1)),
            branch,
        )
        .unwrap();
    let mut request = AgentTranscriptPageRequest {
        session_id: child,
        page_size: 1,
        cursor: None,
        direction: AgentHistorySortDirection::Descending,
        through_revision: None,
    };
    for (source, id) in [(child, 2), (parent, 1)] {
        let page = store.list_items_page(request.clone()).unwrap();
        assert_eq!(page.items.len(), 1);
        assert_eq!(
            (
                page.items[0].source_session_id,
                page.items[0].item_id.value()
            ),
            (source, id)
        );
        request.through_revision = Some(page.through_revision);
        request.cursor = page.older_cursor;
    }
    assert!(request.cursor.is_none());
    store
        .append_commit(AgentConversationCommit {
            measurements: Vec::new(),
            runtime: runtime(parent, 1, 3),
            history_mutations: vec![AgentHistoryMutation::UpsertItemSnapshot {
                item: item(1, 1, "parent after fork"),
            }],
        })
        .unwrap();
    let mut records = hanafubuki_agent_kernel::trajectory::TrajectoryPageRequest::latest(child, 1);
    let tail = store.list_record_page(&records, false).unwrap().unwrap();
    assert_eq!(tail.records[0].source, child);
    records.history.through_revision = Some(tail.revision);
    records.history.cursor = tail.older;
    let first = store.list_record_page(&records, false).unwrap().unwrap();
    assert_eq!(first.records.len(), 1);
    assert_eq!(first.records[0].source, parent);
    assert_eq!(first.records[0].ordinal, 0);
    assert_eq!(first.records[0].items, vec![item(1, 0, "visible")]);
    assert!(first.older.is_none());
    records.history.direction = AgentHistorySortDirection::Ascending;
    records.history.cursor = first.newer;
    assert!(store.list_record_page(&records, true).is_err());
    assert_eq!(
        store
            .list_record_page(&records, false)
            .unwrap()
            .unwrap()
            .records[0]
            .source,
        child
    );
    records.search = Some("different search".into());
    assert!(store.list_record_page(&records, false).is_err());
    records.search = None;
    records.history.session_id = parent;
    assert!(store.list_record_page(&records, false).is_err());
    store.shutdown_session(parent).unwrap();
    store.shutdown_session(child).unwrap();
    assert!(workers
        .shutdown(Instant::now() + Duration::from_secs(2))
        .is_empty());
}

/// A request for the sessions of `cwd` (`None` for every workspace), the
/// first page.
fn cwd_request(cwd: Option<&str>) -> AgentSessionListRequest {
    AgentSessionListRequest {
        with_turns: false,
        page_size: 10,
        cursor: None,
        lifecycle: AgentSessionLifecycle::Available,
        direction: AgentHistorySortDirection::Descending,
        search: None,
        parent: Default::default(),
        cwd: cwd.map(str::to_string),
    }
}

#[test]
fn only_sessions_with_turns_are_counted_before_paging_and_the_cursor_keeps_that_filter() {
    let (_temporary, _paths, workers, store) = open_store();
    let mut ids = Vec::new();
    let mut request = AgentSessionListRequest {
        page_size: 1,
        with_turns: true,
        ..Default::default()
    };
    for has_turn in [false, true, true, false] {
        let id = store.allocate_session_id().unwrap();
        if ids.len() == 1 {
            let page = store.list_sessions_page(request.clone()).unwrap();
            assert!(page.sessions.is_empty() && page.next_cursor.is_none());
        }
        ids.push(id);
        let state = if has_turn {
            terminal_runtime(id, 0, 1)
        } else {
            runtime(id, 0, 1)
        };
        store
            .create_session(AgentConversationCommit {
                measurements: Vec::new(),
                runtime: state,
                history_mutations: vec![],
            })
            .unwrap();
        store.shutdown_session(id).unwrap();
    }
    let first = store.list_sessions_page(request.clone()).unwrap();
    assert_eq!(first.sessions[0].session_id, ids[2]);
    assert!(first.sessions[0].latest_turn_phase.is_some());
    request.cursor = first.next_cursor;
    assert!(request.cursor.is_some());
    let next = store.list_sessions_page(request.clone()).unwrap();
    assert_eq!(next.sessions[0].session_id, ids[1]);
    assert!(next.next_cursor.is_none());
    request.with_turns = false;
    assert!(matches!(
        store.list_sessions_page(request.clone()),
        Err(hanafubuki_agent_kernel::AgentHistoryStoreError::InvalidCursor(_))
    ));
    request.cursor = None;
    assert_eq!(
        store.list_sessions_page(request.clone()).unwrap().sessions[0].session_id,
        ids[3]
    );

    store
        .connection()
        .unwrap()
        .execute(
            "UPDATE agent_sessions SET summary_json = '{' WHERE session_id = ?",
            [ids[2].value() as i64],
        )
        .unwrap();
    request.with_turns = true;
    let refused = store.list_sessions_page(request.clone()).unwrap();
    assert!(refused.sessions.is_empty() && refused.next_cursor.is_some());
    request.cursor = refused.next_cursor;
    assert_eq!(
        store.list_sessions_page(request).unwrap().sessions[0].session_id,
        ids[1]
    );
    assert!(workers
        .shutdown(Instant::now() + Duration::from_secs(2))
        .is_empty());
}

/// The list narrows to the workspace's sessions, and widens again without
/// one: what the resume picker's filter asks of it.
#[test]
fn the_session_list_is_the_working_directorys_or_every_workspace() {
    let (_temporary, _paths, workers, store) = open_store();
    for (cwd, text) in [("/work/app", "in the app"), ("/work/other", "in the other")] {
        let session_id = store.allocate_session_id().unwrap();
        let mut state = runtime(session_id, 0, 2);
        state.cwd = Some(cwd.to_string());
        store
            .create_session(AgentConversationCommit {
                measurements: Vec::new(),
                runtime: state,
                history_mutations: vec![AgentHistoryMutation::AppendItem {
                    item: item(1, 0, text),
                }],
            })
            .unwrap();
        store.shutdown_session(session_id).unwrap();
    }

    let app = store
        .list_sessions_page(cwd_request(Some("/work/app")))
        .unwrap();
    assert_eq!(app.sessions.len(), 1);
    assert_eq!(app.sessions[0].cwd.as_deref(), Some("/work/app"));

    let every = store.list_sessions_page(cwd_request(None)).unwrap();
    assert_eq!(every.sessions.len(), 2);

    let missing = store
        .list_sessions_page(cwd_request(Some("/work/nowhere")))
        .unwrap();
    assert!(missing.sessions.is_empty());
    assert!(missing.next_cursor.is_none());
    assert!(workers
        .shutdown(Instant::now() + Duration::from_secs(2))
        .is_empty());
}

#[test]
fn cursors_are_bound_to_the_item_or_turn_scope_that_created_them() {
    let (_temporary, _paths, workers, store) = open_store();
    let session_id = store.allocate_session_id().unwrap();
    let mut first = item(1, 0, "turn one");
    first.turn_id = Some(AgentTurnId::new(1));
    let mut second = item(2, 0, "turn two");
    second.turn_id = Some(AgentTurnId::new(2));
    store
        .create_session(AgentConversationCommit {
            measurements: Vec::new(),
            runtime: runtime(session_id, 0, 3),
            history_mutations: vec![
                AgentHistoryMutation::AppendItem {
                    item: first.clone(),
                },
                AgentHistoryMutation::AppendItem { item: second },
            ],
        })
        .unwrap();
    let item_page = store
        .list_items_page(AgentTranscriptPageRequest {
            session_id,
            page_size: 1,
            cursor: None,
            direction: AgentHistorySortDirection::Ascending,
            through_revision: None,
        })
        .unwrap();
    let error = store
        .list_turn_items_page(AgentTurnPageRequest {
            session_id,
            turn_id: AgentTurnId::new(1),
            page_size: 1,
            cursor: item_page.newer_cursor,
            direction: AgentHistorySortDirection::Ascending,
            through_revision: Some(AgentRevision::new(0)),
        })
        .unwrap_err();
    assert!(matches!(
        error,
        hanafubuki_agent_kernel::AgentHistoryStoreError::InvalidCursor(_)
    ));
    let turn_page = store
        .list_turn_items_page(AgentTurnPageRequest {
            session_id,
            turn_id: AgentTurnId::new(1),
            page_size: 10,
            cursor: None,
            direction: AgentHistorySortDirection::Ascending,
            through_revision: None,
        })
        .unwrap();
    assert_eq!(turn_page.items, vec![first]);
    store.shutdown_session(session_id).unwrap();
    assert!(workers
        .shutdown(Instant::now() + Duration::from_secs(2))
        .is_empty());
}

#[test]
fn bounded_pages_have_no_gaps_and_keep_the_original_revision_anchor() {
    let (_temporary, _paths, workers, store) = open_store();
    let session_id = store.allocate_session_id().unwrap();
    store
        .create_session(AgentConversationCommit {
            measurements: Vec::new(),
            runtime: runtime(session_id, 0, 6),
            history_mutations: (1..=5)
                .map(|id| AgentHistoryMutation::AppendItem {
                    item: item(id, 0, &format!("item {id}")),
                })
                .collect(),
        })
        .unwrap();
    let first = store
        .list_items_page(AgentTranscriptPageRequest {
            session_id,
            page_size: 2,
            cursor: None,
            direction: AgentHistorySortDirection::Descending,
            through_revision: None,
        })
        .unwrap();
    assert_eq!(
        first
            .items
            .iter()
            .map(|item| item.item_id.value())
            .collect::<Vec<_>>(),
        vec![5, 4]
    );
    store
        .append_commit(AgentConversationCommit {
            measurements: Vec::new(),
            runtime: runtime(session_id, 1, 7),
            history_mutations: vec![AgentHistoryMutation::AppendItem {
                item: item(6, 0, "late"),
            }],
        })
        .unwrap();
    let second = store
        .list_items_page(AgentTranscriptPageRequest {
            session_id,
            page_size: 2,
            cursor: first.older_cursor,
            direction: AgentHistorySortDirection::Descending,
            through_revision: Some(first.through_revision),
        })
        .unwrap();
    let third = store
        .list_items_page(AgentTranscriptPageRequest {
            session_id,
            page_size: 2,
            cursor: second.older_cursor,
            direction: AgentHistorySortDirection::Descending,
            through_revision: Some(first.through_revision),
        })
        .unwrap();
    assert_eq!(
        second
            .items
            .iter()
            .chain(&third.items)
            .map(|item| item.item_id.value())
            .collect::<Vec<_>>(),
        vec![3, 2, 1]
    );
    store.shutdown_session(session_id).unwrap();
    assert!(workers
        .shutdown(Instant::now() + Duration::from_secs(2))
        .is_empty());
}

#[test]
#[ignore = "repeatable 10k-session / 1m-item SQLite pagination scale check"]
fn scale_pages_remain_bounded_at_ten_thousand_sessions_and_one_million_items() {
    let (_temporary, _paths, workers, store) = open_store();
    let session_id = store.allocate_session_id().unwrap();
    store
        .create_session(AgentConversationCommit {
            measurements: Vec::new(),
            runtime: runtime(session_id, 0, 2),
            history_mutations: vec![AgentHistoryMutation::AppendItem {
                item: item(1, 0, "fixture"),
            }],
        })
        .unwrap();
    store.shutdown_session(session_id).unwrap();
    {
        let _database = store.inner.database_gate.lock();
        let connection = store.connection().unwrap();
        connection
            .execute_batch(
                r#"
WITH RECURSIVE ids(value) AS (
    SELECT 2 UNION ALL SELECT value + 1 FROM ids WHERE value < 10000
)
INSERT INTO agent_sessions(
    session_id, rollout_path, created_at, updated_at, lifecycle, generation, revision,
    checkpoint_revision, model, mode, title, recovery_needed, runtime_json, summary_json
)
SELECT value, printf('/tmp/scale-%d.jsonl', value), '1', printf('%020d', value),
       'available', 0, 0, 0, 'fixture', '"default"', 'fixture', 0,
       (SELECT runtime_json FROM agent_sessions WHERE session_id = 1),
       (SELECT summary_json FROM agent_sessions WHERE session_id = 1)
FROM ids;
WITH RECURSIVE items(value) AS (
    SELECT 2 UNION ALL SELECT value + 1 FROM items WHERE value < 1000000
)
INSERT INTO agent_history_items(
    session_id, item_id, first_record_ordinal, first_item_order, item_revision,
    created_at, item_type, item_json, session_revision
)
SELECT 1, value, value, value, 0, '1', 'user_message',
       (SELECT item_json FROM agent_history_items WHERE session_id = 1 AND item_id = 1), 0
FROM items;
                "#,
            )
            .unwrap();
    }
    let sessions = store
        .list_sessions_page(AgentSessionListRequest {
            page_size: 50,
            ..AgentSessionListRequest::default()
        })
        .unwrap();
    assert_eq!(sessions.sessions.len(), 50);
    assert!(sessions.next_cursor.is_some());
    let items = store
        .list_items_page(AgentTranscriptPageRequest {
            session_id,
            page_size: 100,
            cursor: None,
            direction: AgentHistorySortDirection::Descending,
            through_revision: None,
        })
        .unwrap();
    assert_eq!(items.items.len(), 100);
    assert!(items.older_cursor.is_some());
    assert!(workers
        .shutdown(Instant::now() + Duration::from_secs(2))
        .is_empty());
}
