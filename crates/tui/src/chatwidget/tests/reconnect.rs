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
