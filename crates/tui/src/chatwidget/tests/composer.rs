use super::*;

#[test]
fn only_a_visible_inserted_prefix_authorizes_a_shell_command() {
    for (input, delete) in [
        (" !echo literal".to_string(), false),
        ("x!echo literal".to_string(), true),
        (format!("!echo {}", "x".repeat(1101)), false),
    ] {
        for submit in [KeyCode::Enter, KeyCode::Tab] {
            let (mut chat, events) = chat();
            chat.handle_paste(input.clone());
            if delete {
                chat.handle_key_event(key(KeyCode::Home));
                chat.handle_key_event(key(KeyCode::Delete));
                chat.handle_key_event(key(KeyCode::Right));
            }
            chat.handle_key_event(key(submit));
            let expected = input.trim_start_matches(['x', ' ']);
            assert!(
                matches!(drain(&events).1.as_slice(), [Op::UserInput(msg)] if msg.text == expected)
            );
        }
    }
}

#[test]
fn idle_tab_does_not_run_a_shell_or_complete_its_arguments() {
    let (mut chat, events) = chat();
    let command = "!echo @file $HOME /status";
    chat.handle_paste(command.into());
    chat.handle_key_event(key(KeyCode::Tab));
    assert!(drain(&events).1.is_empty());
    assert_eq!(chat.composer_text(), command);
    assert!(screen(&chat, 100).contains("Shell mode"));
    chat.handle_key_event(key(KeyCode::Enter));
    assert_eq!(
        drain(&events).1,
        [Op::UserShellCommand(command[1..].into())]
    );
}

#[test]
fn a_literal_command_during_a_turn_waits_without_becoming_executable() {
    let (mut chat, events) = chat();
    chat.handle_turn_update(TurnUpdate::Started);
    chat.handle_paste(" !echo literal".into());
    chat.handle_key_event(key(KeyCode::Enter));
    let row = queued_receipt(&events, "!echo literal", false);
    chat.handle_turn_update(TurnUpdate::InputProgress(row));
    chat.handle_key_event(KeyEvent::new(KeyCode::Left, KeyModifiers::SHIFT));
    let ops = drain(&events).1;
    let [Op::ReleaseInput {
        id,
        recall: Some(message),
    }] = ops.as_slice()
    else {
        panic!("missing recall")
    };
    chat.handle_turn_update(TurnUpdate::InputRecalled(id.clone(), message.clone()));
    chat.handle_key_event(key(KeyCode::Tab));
    queued_receipt(&events, "!echo literal", false);
}

#[test]
fn programmatic_prompts_never_grant_shell_access() {
    let (mut chat, events) = chat();
    chat.submit_user_message("!echo message".into());
    assert_eq!(drain(&events).1, [Op::UserInput("!echo message".into())]);
}

#[test]
fn only_the_virtual_prefix_is_removed_and_the_body_can_be_sent_as_text() {
    for remove in [false, true] {
        let (mut chat, events) = chat();
        chat.handle_paste("!!echo @file $env:HTTP_PROXY".into());
        if remove {
            chat.handle_key_event(key(KeyCode::Home));
            chat.handle_key_event(key(KeyCode::Backspace));
            assert_eq!(chat.composer_text(), "!echo @file $env:HTTP_PROXY");
        }
        chat.handle_key_event(key(KeyCode::Enter));
        let body = "!echo @file $env:HTTP_PROXY";
        assert_eq!(
            drain(&events).1,
            [if remove {
                Op::UserInput(body.into())
            } else {
                Op::UserShellCommand(body.into())
            }]
        );
    }
}

#[test]
fn only_elements_expand_even_with_an_identical_label_in_the_script() {
    let (mut chat, events) = chat();
    chat.handle_paste("!echo '[Pasted Content 1101 chars]' ".into());
    let first = "a".repeat(1101);
    let second = "b".repeat(1101);
    chat.handle_paste(first.clone());
    chat.handle_paste(second.clone());
    chat.handle_key_event(key(KeyCode::Enter));
    assert_eq!(
        drain(&events).1,
        [Op::UserShellCommand(format!(
            "echo '[Pasted Content 1101 chars]' {first}{second}"
        ))]
    );
}

fn command(chat: &mut ChatWidget, id: &str, user_shell: bool) {
    chat.handle_turn_update(TurnUpdate::ToolStarted {
        call_id: id.to_owned(),
        name: "exec_command".into(),
        subject: Some("same command".into()),
        user_shell,
        group: None,
    });
}

#[test]
fn enter_waits_when_only_user_commands_run_and_steers_with_a_model_command() {
    for model in [false, true] {
        let (mut chat, events) = chat();
        chat.handle_turn_update(TurnUpdate::Started);
        command(&mut chat, "first", true);
        command(&mut chat, "second", true);
        if model {
            command(&mut chat, "model", false);
        }
        chat.handle_turn_update(TurnUpdate::ToolCompleted {
            call_id: "first".into(),
            is_error: false,
        });
        chat.handle_paste("next".into());
        chat.handle_key_event(key(KeyCode::Enter));
        if model {
            assert_eq!(drain(&events).1, [steer_op(0, "next")]);
        } else {
            queued_receipt(&events, "next", false);
        }
    }
}

#[test]
fn a_pending_manual_compaction_holds_shell_and_text_and_releases_even_on_refusal() {
    let (mut chat, events) = chat();
    chat.handle_turn_update(TurnUpdate::CompactionRequested);
    chat.handle_paste("!pwd".into());
    chat.handle_key_event(key(KeyCode::Enter));
    chat.submit_user_message("and then".into());
    assert!(drain(&events).1.is_empty());
    chat.handle_turn_update(TurnUpdate::CompactionRefused("nothing to summarize".into()));
    assert_eq!(drain(&events).1, [Op::UserShellCommand("pwd".into())]);
    chat.handle_turn_update(TurnUpdate::Started);
    chat.handle_turn_update(TurnUpdate::Ended(TurnEnd::Completed));
    assert_eq!(drain(&events).1, [Op::UserInput("and then".into())]);
}

#[test]
fn only_an_admitted_turn_accepts_an_immediate_insertion() {
    use hanafubuki_agent_session_types::{AgentGeneration, AgentTurnAccepted, AgentTurnId};
    let turn = AgentTurnAccepted {
        session_id: AgentSessionId::new(5),
        turn_id: AgentTurnId::new(6),
        generation: AgentGeneration::new(1),
    };
    let (mut chat, events) = chat();
    chat.handle_turn_update(TurnUpdate::Admitted(turn));
    chat.handle_paste("!pwd".into());
    chat.handle_key_event(key(KeyCode::Enter));
    let command = UserMessage::shell("pwd");
    assert_eq!(
        drain(&events).1,
        [Op::ShellInTurn {
            turn,
            message: command.clone()
        }]
    );
    chat.handle_turn_update(TurnUpdate::ShellRefused(command, "Turn ended.".into()));
    assert!(drain(&events).1.is_empty());
    assert_eq!(chat.composer_text(), "!pwd");
}
