use super::*;
use hanafubuki_agent_session_types::{AgentGeneration, AgentTurnAccepted, AgentTurnId};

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

fn active_turn() -> AgentTurnAccepted {
    AgentTurnAccepted {
        session_id: AgentSessionId::new(5),
        turn_id: AgentTurnId::new(6),
        generation: AgentGeneration::new(1),
    }
}

#[test]
fn streaming_a_plan_holds_enter_while_streaming_an_answer_in_plan_mode_allows_insertion() {
    let turn = active_turn();
    for (key_code, streaming_plan) in [
        (KeyCode::Enter, false),
        (KeyCode::Tab, false),
        (KeyCode::Enter, true),
        (KeyCode::Tab, true),
    ] {
        for text in ["!pwd", "one more check"] {
            let (mut chat, events) = chat();
            chat.mode = AgentSessionMode::Plan;
            chat.handle_turn_update(TurnUpdate::Admitted(turn));
            chat.handle_turn_update(if streaming_plan {
                TurnUpdate::PlanDelta(MESSAGE_ID, "step one".into())
            } else {
                message_delta("answer in progress".into())
            });
            chat.handle_paste(text.into());
            chat.handle_key_event(key(key_code));

            if streaming_plan || key_code == KeyCode::Tab {
                queued_receipt(&events, text, text == "!pwd");
            } else if text == "!pwd" {
                assert_eq!(
                    drain(&events).1,
                    [Op::ShellInTurn {
                        turn,
                        message: UserMessage::shell("pwd")
                    }]
                );
            } else {
                assert_eq!(
                    drain(&events).1,
                    [Op::Steer {
                        turn: Some(turn),
                        id: 0,
                        message: text.into(),
                    }]
                );
            }
        }
    }
}

#[test]
fn a_review_holds_shell_input_locally_but_its_cancel_command_remains_immediate() {
    use crate::agent_bridge::{ReviewCall, ReviewEnd, ReviewReply};
    for code in [KeyCode::Enter, KeyCode::Tab] {
        let (mut chat, events) = chat();
        chat.handle_turn_update(TurnUpdate::Review(ReviewReply::Started("a review".into())));
        chat.handle_paste("!pwd".into());
        chat.handle_key_event(key(code));
        assert!(drain(&events).1.is_empty());
        chat.handle_paste("/review cancel".into());
        chat.handle_key_event(key(KeyCode::Enter));
        assert_eq!(
            drain(&events).1,
            [Op::Command(AgentCommand::Review(ReviewCall::Cancel))]
        );
        chat.handle_turn_update(TurnUpdate::Review(ReviewReply::Ended(ReviewEnd::Cancelled)));
        assert!(drain(&events).1.is_empty());
        assert_eq!(chat.composer_text(), "!pwd");
    }
}

#[test]
fn only_an_admitted_turn_accepts_an_immediate_insertion() {
    let turn = active_turn();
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

#[test]
fn a_successfully_drawn_steer_hint_guards_only_one_interrupt() {
    for (drawn, redrawn) in [(false, false), (true, true), (true, false)] {
        let (mut chat, events) = chat();
        chat.handle_turn_update(TurnUpdate::Started);
        chat.submit_user_message("please check".into());
        if drawn {
            assert!(screen(&chat, 100).contains("interrupt and send"));
            chat.finish_steer_hint_draw();
        }
        chat.handle_turn_update(TurnUpdate::SteeringConsumed(1, Vec::new()));
        chat.handle_turn_update(TurnUpdate::Steered {
            id: 0,
            outcome: SteerOutcome::Accepted(1),
        });
        if redrawn {
            screen(&chat, 100);
            chat.finish_steer_hint_draw();
        }
        drain(&events);
        chat.handle_key_event(key(KeyCode::Esc));
        if drawn && !redrawn {
            assert!(drain(&events).1.is_empty());
            assert!(screen(&chat, 100).contains("Message received"));
            chat.handle_key_event(key(KeyCode::Esc));
        }
        assert_eq!(drain(&events).1, [Op::Interrupt]);
    }
}

#[test]
fn returned_commands_wait_for_their_release_and_for_the_correct_interrupt() {
    let turn = active_turn();
    for early in [false, true] {
        let (mut chat, events) = chat();
        chat.handle_turn_update(TurnUpdate::Admitted(turn));
        chat.queue_user_message(UserMessage::shell("echo one"));
        let mut receipt = queued_receipt(&events, "!echo one", true);
        chat.submit_user_message("steer".into());
        drain(&events);
        chat.handle_key_event(key(KeyCode::Esc));
        assert!(drain(&events).1.is_empty());
        chat.handle_turn_update(TurnUpdate::InputProgress(receipt.clone()));
        assert_eq!(drain(&events).1, [Op::InterruptTurn(turn)]);
        receipt.state = hanafubuki_agent_client_types::AgentInputState::Returned;
        if early {
            chat.handle_turn_update(TurnUpdate::InputProgress(receipt.clone()));
        }
        chat.handle_turn_update(TurnUpdate::Ended(TurnEnd::Interrupted));
        if !early {
            chat.handle_turn_update(TurnUpdate::InputProgress(receipt.clone()));
        }
        chat.handle_turn_update(TurnUpdate::Steered {
            id: 0,
            outcome: SteerOutcome::NotDelivered,
        });
        chat.handle_turn_update(TurnUpdate::InterruptResult(turn, Ok(())));
        assert_eq!(
            drain(&events).1,
            [Op::ReleaseInput {
                id: receipt.id.clone(),
                recall: None
            }]
        );
        chat.handle_turn_update(TurnUpdate::InputReleased(receipt.id.clone(), Ok(())));
        assert_eq!(drain(&events).1, [Op::UserInput("steer".into())]);
        chat.handle_turn_update(TurnUpdate::Admitted(AgentTurnAccepted {
            turn_id: AgentTurnId::new(7),
            ..turn
        }));
        let next = queued_receipt(&events, "!echo one", true);
        assert_ne!(next.id, receipt.id);
        chat.handle_turn_update(TurnUpdate::InputProgress(receipt));
        assert!(drain(&events).1.is_empty());
        assert!(chat.composer_text().is_empty());
    }
}

#[test]
fn unconfirmed_steering_is_never_resent_and_a_failed_submission_unblocks_the_next() {
    let (mut chat, events) = chat();
    chat.handle_turn_update(TurnUpdate::Started);
    chat.submit_user_message("check delivery".into());
    drain(&events);
    chat.queue_user_message("first");
    let first = queued_receipt(&events, "first", false);
    chat.queue_user_message("second");
    assert!(drain(&events).1.is_empty());
    chat.handle_turn_update(TurnUpdate::InputError(
        first.id,
        "not received".into(),
        true,
    ));
    let mut second = queued_receipt(&events, "second", false);
    second.state = hanafubuki_agent_client_types::AgentInputState::Cancelled;
    chat.handle_turn_update(TurnUpdate::InputProgress(second));
    drain(&events);
    chat.handle_turn_update(TurnUpdate::Ended(TurnEnd::Completed));
    chat.handle_turn_update(TurnUpdate::Steered {
        id: 0,
        outcome: SteerOutcome::Unknown,
    });
    assert!(drain(&events).1.is_empty());
    assert_eq!(chat.composer_text(), "check delivery\nfirst");
}

#[test]
fn vim_runs_during_a_task_and_stays_a_main_conversation_command() {
    let (mut widget, events) = chat();
    widget.handle_turn_update(TurnUpdate::Started);
    widget.set_composer_text("/vim ".into());
    widget.handle_key_event(key(KeyCode::Enter));
    assert_eq!(widget.composer_text(), "");
    assert!(!widget.has_pending_input());
    assert!(events.try_iter().any(|event| matches!(
        event,
        AppEvent::Command(crate::app_event::AppCommand::ToggleVim)
    )));
    let (mut side, _events) = chat();
    side.allow_side_commands(true);
    side.set_composer_text("/vim ".into());
    side.handle_key_event(key(KeyCode::Enter));
    assert_eq!(side.composer_text(), "/vim ");
}

#[test]
fn clicking_a_command_or_an_argument_is_independent_of_keyboard_bindings() {
    use ratatui::crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
    fn choose(chat: &mut ChatWidget, label: &str) {
        let drawn = screen(chat, 86);
        let (row, line) = drawn
            .lines()
            .enumerate()
            .find(|(_, line)| line.contains(label))
            .unwrap_or_else(|| panic!("no {label} in {drawn}"));
        let column = line[..line.find(label).unwrap()].chars().count();
        let mut mouse = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            row: row as u16,
            column: column as u16,
            modifiers: KeyModifiers::NONE,
        };
        assert!(chat.handle_picker_mouse(mouse));
        mouse.kind = MouseEventKind::Up(MouseButton::Left);
        assert!(chat.handle_picker_mouse(mouse));
    }
    let (mut chat, events) = chat();
    let (map, warnings) = keymap::Keymap::resolve(
        &[(
            "composer".to_owned(),
            [
                ("submit".to_owned(), vec!["f8".into()]),
                ("queue".to_owned(), vec![]),
            ]
            .into(),
        )]
        .into(),
    );
    assert!(warnings.is_empty(), "{warnings:?}");
    keymap::install(map);
    chat.handle_paste("/stat".into());
    choose(&mut chat, "/status");
    assert!(matches!(
        drain(&events).1.as_slice(),
        [Op::EnsureSession, Op::Command(AgentCommand::Status(_))]
    ));
    let (mut chat, events) = super::chat();
    chat.handle_paste("/raw o".into());
    choose(&mut chat, "on");
    keymap::install(keymap::Keymap::default());
    assert_eq!(chat.composer_text().trim_end(), "/raw on");
    assert!(drain(&events).1.is_empty());
    chat.handle_key_event(KeyEvent::new(KeyCode::F(7), KeyModifiers::NONE));
    assert_eq!(chat.composer_text(), "/raw o");
}

#[test]
fn another_tuis_started_input_is_written_into_the_shared_conversation() {
    use hanafubuki_agent_client_types::{AgentInputDraft, AgentInputReceipt, AgentInputState};
    let (mut chat, events) = chat();
    let turn = active_turn();
    let receipt = AgentInputReceipt {
        id: "from-the-other-tui".into(),
        state: AgentInputState::Started { turn },
        draft: Some(AgentInputDraft {
            text: "typed over there".into(),
            shell: false,
            images: Vec::new(),
        }),
    };
    chat.handle_turn_update(TurnUpdate::InputProgress(receipt));
    let cells = drain(&events).0;
    assert!(
        cells.iter().any(|cell| cell.contains("typed over there")),
        "the message the other TUI sent is shown: {cells:?}"
    );
}

#[test]
fn another_tuis_prompt_from_the_transcript_is_shown_once() {
    use hanafubuki_agent_client_types::AgentTranscriptEntry;
    let (mut chat, events) = chat();
    let item = |text: &str| AgentTranscriptEntry::User {
        text: text.into(),
        images: Vec::new(),
        starts_turn: true,
    };
    chat.handle_turn_update(TurnUpdate::UserPrompts(vec![
        item("first over there"),
        item("second over there"),
    ]));
    let cells = drain(&events).0;
    assert!(cells.iter().any(|c| c.contains("first over there")));
    assert!(cells.iter().any(|c| c.contains("second over there")));
    chat.handle_turn_update(TurnUpdate::UserPrompts(vec![item("second over there")]));
    assert!(
        drain(&events).0.is_empty(),
        "already shown prompts are skipped"
    );
}
