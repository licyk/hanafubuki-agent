use super::*;
use crate::agent_bridge::WorkSnapshot;

fn work(id: &str, text: &str, done: bool) -> TurnUpdate {
    TurnUpdate::Work(WorkSnapshot {
        id: id.to_string(),
        title: "Working activity".to_string(),
        subject: None,
        review_status: None,
        text: Some(text.to_string()),
        started_at: 1_000,
        completed_at: done.then_some(2_000),
        warning: None,
        committed: false,
    })
}

#[test]
fn concurrent_work_entries_update_in_place_and_end_once() {
    let (mut chat, events) = chat();
    chat.handle_turn_update(work("compaction:1", "partial", false));
    chat.handle_turn_update(work("permission-review:1", "", false));
    chat.handle_turn_update(work("permission-review:2", "", false));
    assert_eq!(chat.work_entries.len(), 3);
    assert!(chat.has_live_entries());
    chat.handle_turn_update(work("compaction:1", "partial summary", false));
    chat.handle_turn_update(work("compaction:1", "partial summary", true));
    chat.handle_turn_update(work("compaction:1", "duplicate", true));
    chat.handle_turn_update(work("permission-review:1", "approved", true));
    chat.handle_turn_update(work("permission-review:2", "denied", true));
    assert!(!chat.has_live_entries());
    let mut inserted = 0;
    let mut completed = 0;
    for event in events.try_iter() {
        match event {
            AppEvent::InsertLiveEntry(_) => inserted += 1,
            AppEvent::LiveEntryCompleted(_) => completed += 1,
            _ => {}
        }
    }
    assert_eq!((inserted, completed), (3, 3));
    assert_eq!(
        chat.work_entries["compaction:1"]
            .cell()
            .copy_source()
            .as_deref(),
        Some("partial summary")
    );
}

#[test]
fn reopening_failed_work_keeps_partial_text_and_completed_history_is_not_duplicated() {
    for committed in [false, true] {
        let (mut chat, events) = chat();
        let TurnUpdate::Work(mut snapshot) = work("compaction:1", "partial summary", true) else {
            unreachable!()
        };
        snapshot.committed = committed;
        snapshot.title = if committed {
            "Context compacted"
        } else {
            "Context compaction cancelled"
        }
        .to_string();
        chat.handle_turn_update(TurnUpdate::SessionOpened(OpenedSession {
            commands: Default::default(),
            consumed: None,
            replay: Default::default(),
            status: None,
            directory: None,
            running: None,
            work: Some(snapshot.clone()),
            target: crate::agent_bridge::InputTarget::Session(AgentSessionId::new(7)),
            model: "fixture-model".to_string(),
            mode: hanafubuki_agent::AgentSessionMode::Default,
            transcript: if committed {
                vec![ReplayedItem::Compacted {
                    turn: None,
                    item_id: 4,
                    summary: "partial summary".to_string(),
                }]
            } else {
                vec![]
            },
            older: None,
            setup_needed: Default::default(),
        }));
        chat.handle_turn_update(TurnUpdate::Work(snapshot));
        let (cells, _) = drain(&events);
        let text = cells.join("\n");
        assert_eq!(text.matches("Context compact").count(), 1, "{text}");
        assert!(!chat.has_live_entries());
        assert_eq!(
            chat.work_entries["compaction:1"]
                .cell()
                .copy_source()
                .as_deref(),
            Some("partial summary")
        );
    }
}

#[test]
fn saved_review_replays_its_original_duration_and_rationale() {
    let (chat, _) = chat();
    let snapshot = hanafubuki_agent::AgentTranscriptReview {
        turn: None,
        review_id: "saved".into(),
        action: "run command".into(),
        status: hanafubuki_agent::PermissionReviewStatus::Denied,
        rationale: Some("Outside the requested scope".into()),
        started_at: 1_000,
        completed_at: 3_500,
    };
    let cells = chat.replayed_cells(vec![ReplayedItem::PermissionReview(snapshot)]);
    let lines = cells[0]
        .transcript_lines(120)
        .into_iter()
        .map(|line| line.to_string())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        lines.contains("Automatic approval review denied · 2.5s\n  └ run command"),
        "{lines}"
    );
    assert!(lines.contains("Outside the requested scope"), "{lines}");
    assert!(cells[0].transcript_animation_tick().is_none());
}

#[test]
fn a_committed_final_plan_offers_implementation_once() {
    let (mut chat, events) = chat();
    chat.mode = hanafubuki_agent::AgentSessionMode::Plan;
    let message = hanafubuki_agent::AgentMessageId::new(19);
    chat.handle_turn_update(TurnUpdate::Started);
    chat.handle_turn_update(TurnUpdate::PlanDelta(message, "Inspect the input".into()));
    chat.handle_turn_update(TurnUpdate::PlanCompleted(message));
    chat.handle_turn_update(TurnUpdate::CompletedAnswer(message, Default::default()));
    let offers = drain(&events)
        .1
        .into_iter()
        .filter(|op| matches!(op,Op::Command(AgentCommand::ShowPlan(id)) if *id == message))
        .count();
    assert_eq!(offers, 1);
    chat.handle_turn_update(TurnUpdate::CompletedAnswer(message, Default::default()));
    assert!(!drain(&events)
        .1
        .into_iter()
        .any(|op| matches!(op, Op::Command(AgentCommand::ShowPlan(_)))));
}
