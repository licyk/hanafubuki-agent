use super::*;
use hanafubuki_agent_session_types::{AgentMessageId, AgentMessagePhase, AgentTurnTiming};

fn message(source: u64, id: u64, phase: Option<AgentMessagePhase>) -> ReplayedItem {
    ReplayedItem::Assistant {
        text: format!("message {id}"),
        turn: Some((source, 1)),
        message_id: Some(AgentMessageId::new(id)),
        phase,
    }
}

#[test]
fn replay_links_earlier_findings_to_their_own_final_answer_across_pages() {
    let (chat, _) = chat();
    let answer = AgentMessageId::new(3);
    let latest = chat.replayed_cells(vec![
        ReplayedItem::FinalAnswer {
            source: 1,
            turn: 1,
            message_id: Some(answer),
        },
        message(1, 3, None),
        ReplayedItem::TurnTiming {
            source: 1,
            turn: 1,
            timing: AgentTurnTiming {
                turn_working_millis: Some(9000),
                ..Default::default()
            },
        },
    ]);
    let header = &latest[0];
    assert!(header.display_lines(80).is_empty());
    assert!(latest[1].tool_turn().is_none());
    let earlier = chat.replayed_cells(vec![
        message(1, 2, Some(AgentMessagePhase::Commentary)),
        message(2, 2, None),
    ]);
    assert!(earlier[0].tool_turn().unwrap().active());
    assert!(!earlier.last().unwrap().tool_turn().unwrap().active());
    assert_eq!(header.display_lines(80)[0].to_string(), "  ▸ Worked for 9s");
    assert_eq!(
        header.expanded_lines(80)[0].to_string(),
        "  ▾ Worked for 9s"
    );
    chat.fold_enabled
        .store(false, std::sync::atomic::Ordering::Relaxed);
    assert!(!earlier[0].tool_turn().unwrap().active());
    assert!(header.display_lines(80).is_empty());
}

#[test]
fn an_idless_completion_cannot_hide_replies_on_an_older_page() {
    let (chat, _) = chat();
    let latest = chat.replayed_cells(vec![ReplayedItem::FinalAnswer {
        source: 1,
        turn: 1,
        message_id: None,
    }]);
    assert!(latest.is_empty());
    let older = chat.replayed_cells(vec![
        ReplayedItem::Assistant {
            text: "Classic reply".into(),
            turn: None,
            message_id: None,
            phase: None,
        },
        message(1, 4, Some(AgentMessagePhase::FinalAnswer)),
    ]);
    assert_eq!(older[0].copy_source().as_deref(), Some("Classic reply"));
    assert!(older[0].tool_turn().is_none());
    assert!(older
        .iter()
        .any(|cell| cell.copy_source().as_deref() == Some("message 4")
            && cell.tool_turn().is_none_or(|turn| !turn.active())));
}

#[test]
fn one_sampling_step_can_stream_its_final_answer_before_completing_its_commentary() {
    let (mut chat, events) = chat_in(true);
    let finding = AgentMessageId::new(1);
    let answer = AgentMessageId::new(2);
    let commentary = Some(AgentMessagePhase::Commentary);
    let final_phase = Some(AgentMessagePhase::FinalAnswer);
    for update in [
        TurnUpdate::Started,
        TurnUpdate::AssistantPhase(finding, commentary, false),
        TurnUpdate::MessageDelta(finding, "Finding".into()),
        TurnUpdate::AssistantPhase(answer, final_phase, false),
        TurnUpdate::MessageDelta(answer, "Answer".into()),
        TurnUpdate::AssistantPhase(finding, commentary, true),
        TurnUpdate::AssistantPhase(answer, final_phase, true),
        TurnUpdate::CompletedAnswer(answer, Default::default()),
        TurnUpdate::Ended(TurnEnd::Completed),
    ] {
        chat.handle_turn_update(update);
    }
    let cells = events
        .try_iter()
        .filter_map(|event| match event {
            AppEvent::ConsolidateStream(done) => Some(done.cell),
            AppEvent::InsertHistoryCell(cell) => {
                if let Some(summary) = cell
                    .as_any()
                    .downcast_ref::<history_cell::TurnToolsSummary>()
                {
                    summary.0.mount();
                }
                None
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(cells.len(), 2);
    assert_eq!(cells[0].copy_source().as_deref(), Some("Finding"));
    assert!(cells[0].tool_turn().unwrap().active());
    assert_eq!(cells[1].copy_source().as_deref(), Some("Answer"));
    assert!(cells[1].tool_turn().is_none());
}

#[test]
fn an_unlabelled_reply_reopens_when_work_continues_and_only_the_final_text_stays_outside() {
    let (mut chat, _) = chat_in(true);
    let first = AgentMessageId::new(1);
    let tentative = AgentMessageId::new(2);
    let answer = AgentMessageId::new(3);
    chat.handle_turn_update(TurnUpdate::Started);
    chat.handle_turn_update(TurnUpdate::AssistantPhase(
        first,
        Some(AgentMessagePhase::Commentary),
        false,
    ));
    chat.handle_turn_update(TurnUpdate::MessageDelta(
        first,
        "Checking the configuration.".into(),
    ));
    let turn = chat.turn_details();
    turn.mount();
    assert!(!turn.active());

    chat.handle_turn_update(TurnUpdate::AssistantPhase(tentative, None, false));
    chat.handle_turn_update(TurnUpdate::MessageDelta(
        tentative,
        "One more check.".into(),
    ));
    assert!(turn.active());
    assert!(chat.collecting_turn_details().is_some());
    chat.handle_turn_update(TurnUpdate::AssistantPhase(
        first,
        Some(AgentMessagePhase::Commentary),
        true,
    ));
    assert!(turn.active());
    chat.handle_turn_update(TurnUpdate::ToolStarted {
        call_id: "check".into(),
        name: "read_file".into(),
        user_shell: false,
        group: None,
        subject: None,
    });
    assert!(!turn.active());
    chat.handle_turn_update(TurnUpdate::ToolCompleted {
        call_id: "check".into(),
        is_error: false,
    });
    chat.handle_turn_update(TurnUpdate::AssistantPhase(answer, None, false));
    chat.handle_turn_update(TurnUpdate::MessageDelta(
        answer,
        "The configuration is valid.".into(),
    ));
    assert!(turn.active());
    assert!(turn.message(tentative).parent().is_some());
    assert!(turn.message(answer).parent().is_none());
    chat.handle_turn_update(TurnUpdate::Ended(TurnEnd::Interrupted));
    assert!(!turn.active());
}

#[test]
fn an_answer_plan_stays_visible_while_its_draft_and_background_updates_fold() {
    let (chat, _) = chat();
    let key = Some((8, 1));
    let plan = |id| ReplayedItem::Plan {
        text: format!("Plan {id}"),
        turn: key,
        message_id: Some(AgentMessageId::new(id)),
    };
    let latest = chat.replayed_cells(vec![
        ReplayedItem::FinalAnswer {
            source: 8,
            turn: 1,
            message_id: Some(AgentMessageId::new(4)),
        },
        plan(4),
    ]);
    let earlier = chat.replayed_cells(vec![
        plan(2),
        ReplayedItem::BackgroundUpdates {
            turn: key,
            summaries: vec!["tests finished".into()],
        },
    ]);
    assert!(earlier
        .iter()
        .all(|cell| cell.tool_turn().is_some_and(|turn| turn.active())));
    assert!(latest[1].tool_turn().is_none());
    assert_eq!(latest[1].copy_source().as_deref(), Some("Plan 4"));
}
