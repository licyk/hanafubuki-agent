// Modified from OpenAI Codex e03a040551 (Apache-2.0).

use super::*;

#[test]
fn losing_the_connection_freezes_the_tool_without_inventing_a_cancellation() {
    let (mut chat, _events) = chat();
    chat.handle_turn_update(TurnUpdate::Started);
    chat.on_tool_started(
        "shell".into(),
        "exec_command".into(),
        Some("cargo test".into()),
        true,
        None,
    );
    let cell = chat.running_tools[0].1.clone();
    cell.update(|cell| {
        cell.execution_status(
            "shell",
            hanafubuki_agent::AgentExecutionProgressStatus::Running,
            None,
        );
        cell.push_output("shell", "compiling", false);
    });
    chat.handle_turn_update(TurnUpdate::Ended(TurnEnd::Disconnected));
    let text = cell_text(cell.as_ref());
    assert!(
        text.contains("Status unknown") && text.contains("cargo test"),
        "{text}"
    );
    assert!(
        text.contains("compiling") && !text.contains("cancelled"),
        "{text}"
    );
    assert!(!chat.is_task_running());
}

#[test]
fn disconnect_keeps_text_and_shell_editable_and_only_accepts_visible_local_commands() {
    for draft in [
        "draft",
        "!printf still-here",
        "/plan wait",
        "/remote local\nquit",
    ] {
        let (mut chat, events) = chat();
        chat.handle_turn_update(TurnUpdate::Ended(TurnEnd::Disconnected));
        chat.set_composer_text(draft.into());
        chat.handle_key_event(key(KeyCode::Enter));
        let (messages, ops) = drain(&events);
        assert!(ops.is_empty(), "{draft:?} {ops:?}");
        assert_eq!(chat.composer_text(), draft);
        assert!(messages.join(" ").contains("Disconnected"), "{messages:?}");
    }
    let (mut chat, events) = chat();
    chat.handle_turn_update(TurnUpdate::Ended(TurnEnd::Disconnected));
    chat.set_composer_text("/remote local".into());
    chat.handle_key_event(key(KeyCode::Enter));
    assert!(
        matches!(drain(&events).1.as_slice(), [Op::Command(AgentCommand::Session(crate::agent_bridge::SessionCall::Remote(Some(s))))] if s=="local")
    );
}

#[test]
fn control_loss_allows_recovery_but_requires_fresh_receipts_before_submission() {
    let (mut chat, events) = chat();
    let id = AgentSessionId::new(81);
    chat.handle_turn_update(TurnUpdate::SessionOpened(fixtures::opened(Some(id))));
    drain(&events);
    chat.handle_turn_update(TurnUpdate::Ended(TurnEnd::ControlLost));
    chat.set_composer_text("!echo confirmed".into());
    chat.handle_key_event(key(KeyCode::Enter));
    assert!(drain(&events).1.is_empty());
    assert!(screen(&chat, 100).contains("Session unavailable"));
    chat.handle_turn_update(TurnUpdate::SessionOpened(fixtures::opened(Some(id))));
    chat.handle_key_event(key(KeyCode::Enter));
    assert!(drain(&events).1.is_empty());
    assert!(screen(&chat, 100).contains("Checking queued inputs"));
    chat.handle_turn_update(TurnUpdate::ServerInputs(Err("lost".into())));
    chat.handle_key_event(key(KeyCode::Enter));
    assert!(drain(&events).1.is_empty());
    assert_eq!(chat.composer_text(), "!echo confirmed");
    chat.handle_turn_update(TurnUpdate::SessionOpened(fixtures::opened(Some(id))));
    chat.handle_turn_update(TurnUpdate::ServerInputs(Ok(Vec::new())));
    assert!(drain(&events).1.is_empty());
    chat.handle_key_event(key(KeyCode::Enter));
    assert_eq!(
        drain(&events).1,
        vec![Op::UserShellCommand("echo confirmed".into())]
    );
}

fn running_turn() -> hanafubuki_agent_session_types::AgentTurnAccepted {
    use hanafubuki_agent_session_types::{AgentGeneration, AgentTurnAccepted, AgentTurnId};
    AgentTurnAccepted {
        session_id: AgentSessionId::new(8),
        turn_id: AgentTurnId::new(30),
        generation: AgentGeneration::new(1),
    }
}

#[test]
fn a_reconnected_turn_keeps_an_unread_steer_without_resending_it() {
    let turn = running_turn();
    let (mut chat, events) = chat();
    chat.handle_turn_update(TurnUpdate::Admitted(turn));
    chat.submit_user_message("pending".into());
    let [Op::Steer { id, .. }] = drain(&events).1[..] else {
        panic!("steer");
    };
    chat.handle_turn_update(TurnUpdate::Steered {
        id,
        outcome: SteerOutcome::Accepted(7),
    });
    chat.handle_turn_update(TurnUpdate::Ended(TurnEnd::Disconnected));
    let mut opened = fixtures::opened(Some(turn.session_id));
    opened.running = Some(turn);
    chat.handle_turn_update(TurnUpdate::SessionOpened(opened));
    chat.handle_turn_update(TurnUpdate::ServerInputs(Ok(vec![])));
    assert!(chat.has_pending_input());
    assert!(chat.composer_is_empty());
    chat.handle_turn_update(TurnUpdate::SteeringConsumed(7, Vec::new()));
    assert!(!chat.has_pending_input());
    let (cells, ops) = drain(&events);
    assert_eq!(cells.iter().filter(|s| s.contains("pending")).count(), 1);
    assert!(!ops
        .iter()
        .any(|op| matches!(op, Op::Steer { .. } | Op::UserInput(_))));
}

#[test]
fn a_lost_queue_reply_with_no_recovered_receipt_is_returned_once_only_for_editing() {
    let turn = running_turn();
    let (mut chat, events) = chat();
    let target = crate::agent_bridge::InputTarget::Session(turn.session_id);
    chat.bind_input_target(target);
    chat.handle_turn_update(TurnUpdate::Admitted(turn));
    chat.queue_user_message(UserMessage::shell("echo check"));
    let ops = drain(&events).1;
    let [Op::QueueInput { id, .. }] = ops.as_slice() else {
        panic!("submit");
    };
    let id = id.clone();
    chat.handle_turn_update(TurnUpdate::InputError(id, "lost reply".into(), false));
    chat.handle_turn_update(TurnUpdate::Ended(TurnEnd::Disconnected));
    chat.handle_turn_update(TurnUpdate::SessionOpened(fixtures::opened(Some(
        turn.session_id,
    ))));
    chat.handle_turn_update(TurnUpdate::ServerInputs(Ok(Vec::new())));
    chat.handle_turn_update(TurnUpdate::ServerInputs(Ok(Vec::new())));
    assert_eq!(chat.composer_text(), "!echo check");
    assert!(!chat.has_pending_input());
    assert!(!drain(&events)
        .1
        .iter()
        .any(|op| matches!(op, Op::QueueInput { .. } | Op::UserShellCommand(_))));
}

#[test]
fn a_snapshot_only_settles_an_accepted_steer_for_the_matching_turn_and_generation() {
    for same in [false, true] {
        let turn = running_turn();
        let (mut chat, events) = chat();
        chat.handle_turn_update(TurnUpdate::Admitted(turn));
        chat.submit_user_message("steering text".into());
        let [Op::Steer { id, .. }] = drain(&events).1[..] else {
            panic!("steer");
        };
        chat.handle_turn_update(TurnUpdate::Ended(TurnEnd::Disconnected));
        chat.handle_turn_update(TurnUpdate::Steered {
            id,
            outcome: SteerOutcome::Accepted(5),
        });
        let mut opened = fixtures::opened(Some(turn.session_id));
        let mut last = turn;
        if !same {
            last.generation = hanafubuki_agent_session_types::AgentGeneration::new(2);
        }
        opened.consumed = Some((last, 5));
        chat.handle_turn_update(TurnUpdate::SessionOpened(opened));
        chat.handle_turn_update(TurnUpdate::ServerInputs(Ok(vec![])));
        assert!(!chat.has_pending_input());
        assert_eq!(
            chat.composer_text(),
            if same { "" } else { "steering text" }
        );
        assert!(!drain(&events)
            .1
            .iter()
            .any(|op| matches!(op, Op::UserInput(_) | Op::Steer { .. })));
    }
}

#[test]
fn a_failed_switch_restores_the_previous_permission_without_submitting_the_draft() {
    for offline in [false, true] {
        let (mut chat, events) = chat();
        if offline {
            chat.handle_turn_update(TurnUpdate::Ended(TurnEnd::Disconnected));
        }
        chat.handle_turn_update(TurnUpdate::Switching);
        chat.set_composer_text("draft".into());
        chat.handle_key_event(key(KeyCode::Enter));
        chat.handle_turn_update(TurnUpdate::SwitchFailed("not connected".into()));
        assert_eq!(chat.composer_text(), "draft");
        assert!(drain(&events).1.is_empty());
        chat.handle_key_event(key(KeyCode::Enter));
        if offline {
            assert!(drain(&events).1.is_empty());
        } else {
            assert_eq!(drain(&events).1, [Op::UserInput("draft".into())]);
        }
    }
}

#[test]
fn welcome_drafts_are_parked_by_endpoint_on_replay() {
    let (mut chat, events) = chat();
    let welcome = |endpoint: Option<&str>| {
        let mut session = fixtures::opened(None);
        session.target = crate::agent_bridge::InputTarget::Welcome(endpoint.map(str::to_owned));
        TurnUpdate::SessionOpened(session)
    };
    chat.handle_turn_update(welcome(None));
    drain(&events);
    chat.set_composer_text("local".into());
    chat.handle_turn_update(welcome(Some("ws://other")));
    assert!(chat.composer_is_empty());
    chat.set_composer_text("!pwd".into());
    chat.handle_turn_update(welcome(None));
    assert_eq!(chat.composer_text(), "local");
    chat.handle_turn_update(welcome(Some("ws://other")));
    assert_eq!(chat.composer_text(), "!pwd");
    assert!(!chat.has_pending_input());
    assert!(drain(&events).1.is_empty());
}

#[test]
fn exclusive_control_makes_the_composer_read_only_until_shared_again() {
    use crate::bottom_pane::Access;
    let (mut chat, events) = chat();
    let id = AgentSessionId::new(81);
    chat.handle_turn_update(TurnUpdate::SessionOpened(fixtures::opened(Some(id))));
    drain(&events);
    chat.handle_turn_update(TurnUpdate::SessionControl { can_write: false });
    assert_eq!(chat.bottom_pane.composer.access, Access::ReadOnly);
    assert!(screen(&chat, 100).contains("Read-only"));
    chat.set_composer_text("blocked".into());
    chat.handle_key_event(key(KeyCode::Enter));
    assert!(
        drain(&events).1.is_empty(),
        "a read-only session sends nothing"
    );
    chat.handle_turn_update(TurnUpdate::SessionControl { can_write: true });
    assert_eq!(chat.bottom_pane.composer.access, Access::Ready);
    chat.handle_key_event(key(KeyCode::Enter));
    assert!(
        !drain(&events).1.is_empty(),
        "shared control lets the draft be sent"
    );
}
