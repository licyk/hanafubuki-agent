use super::*;
use hanafubuki_agent_session_types::{AgentMessageId, AgentMessagePhase, AgentTurnTiming};

fn message(source: u64, id: u64, phase: Option<AgentMessagePhase>) -> ReplayedItem {
    ReplayedItem::Assistant {
        text: format!("message {id}"),
        turn: Some((source, 1)),
        message_id: AgentMessageId::new(id),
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
            message_id: answer,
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
