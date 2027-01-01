//! A tool call shows what its tool's presenter says, read off the app
//! loop's thread once it finished, live and replayed, in both
//! presentations: here `read_file`, its lines collapsed, its text numbered
//! expanded; and a command's output as it streams, before it finished.

use hanafubuki_agent::test_support::{assistant_events, tool_events};
use ratatui::crossterm::event::KeyCode;

use super::{command_call, has_output_row, Harness};
use crate::transcript_mode::TranscriptMode;

#[test]
fn a_running_commands_output_streams_into_its_entry_in_both_presentations() {
    // The command prints, then waits for the test to create `gate`.
    let command = if cfg!(windows) {
        "echo live-first; [Console]::Out.Flush(); while (-not (Test-Path gate)) { Start-Sleep -Milliseconds 100 }; echo live-second"
    } else {
        "echo live-first; while [ ! -e gate ]; do sleep 0.1; done; echo live-second"
    };
    for mode in [TranscriptMode::Owned, TranscriptMode::Terminal] {
        let mut harness = Harness::start_with(
            vec![
                command_call(&format!("{command}\n# full-script-tail")),
                assistant_events("The command ran."),
            ],
            true,
            mode,
        );
        harness.type_and_submit("Run the command.");
        harness.pump_until_screen_shows("Yes, proceed");
        harness.key(KeyCode::Char('y'));
        harness.pump_until("the first line, streamed", |harness| {
            has_output_row(&harness.screen(), "live-first")
        });
        let screen = harness.screen();
        assert!(screen.contains("Running echo live-first"), "{screen}");

        let command_cell = harness
            .app
            .transcript_cells
            .iter()
            .find(|cell| cell.activity_ids() == ["tool:call-tool"])
            .unwrap();
        let cell_lines = command_cell
            .display_lines(super::WIDTH)
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n");
        assert!(!has_output_row(&cell_lines, "live-second"), "{screen}");
        assert!(command_cell
            .display_lines(super::WIDTH)
            .iter()
            .all(|line| !line.to_string().contains("full-script-tail")));
        harness.click_on("+ Show details");
        harness.pump_until("the final line of the expanded script", |h| {
            h.rows()
                .iter()
                .any(|row| row.trim() == "# full-script-tail")
        });
        harness.click_on("− Hide details");

        std::fs::write(harness.home.path().join("project").join("gate"), "").unwrap();
        harness.pump_until("the answer", |harness| {
            harness.screen().contains("The command ran.")
        });
        harness.unfold_tools();
        harness.pump_until("the finished command's output", |harness| {
            let screen = harness.screen();
            screen.contains("Ran echo live-first") && has_output_row(&screen, "live-second")
        });
        assert!(has_output_row(&harness.screen(), "live-first"));
    }
}

#[test]
fn expanded_output_keeps_every_received_line_when_the_model_result_is_limited() {
    let args = serde_json::json!({
        "cmd": if cfg!(windows) { "Get-Content payload.txt" } else { "cat payload.txt" },
        "max_output_bytes": 256,
        "yield_time_ms": 30_000
    });
    let mut harness = Harness::start_with(
        vec![
            tool_events("exec_command", &args.to_string()),
            assistant_events("Read the payload."),
        ],
        true,
        TranscriptMode::Owned,
    );
    let mut lines: Vec<_> = (0..800).map(|n| format!("payload entry {n:04}")).collect();
    lines[400] = format!("{} middle-line-tail", "x".repeat(17_000));
    std::fs::write(
        harness.home.path().join("project/payload.txt"),
        lines.join("\n"),
    )
    .unwrap();
    harness.type_and_submit("Read the payload file.");
    harness.pump_until_screen_shows("Yes, proceed");
    harness.key(KeyCode::Char('y'));
    harness.pump_until_screen_shows("Read the payload.");
    harness.pump_until_turn_ends();
    harness.pump_until("the completed command display", |h| {
        h.app.transcript_cells.iter().any(|cell| {
            cell.expanded_lines(super::WIDTH)
                .iter()
                .any(|line| line.to_string().contains('✓'))
        })
    });
    assert!(!harness.transcript().contains("middle-line-tail"));
    let details = harness
        .app
        .transcript_cells
        .iter()
        .flat_map(|cell| cell.expanded_lines(super::WIDTH))
        .map(|line| line.to_string())
        .collect::<Vec<_>>()
        .join("\n");
    for expected in [
        "payload entry 0000",
        "payload entry 0399",
        "middle-line-tail",
        "payload entry 0401",
        "payload entry 0799",
    ] {
        assert!(details.contains(expected), "missing {expected}");
    }
    assert!(!details.contains("bytes omitted"));
}

#[test]
fn a_yielded_command_keeps_streaming_until_the_process_exits() {
    let command = if cfg!(windows) {
        "while (-not (Test-Path gate)) { Start-Sleep -Milliseconds 100 }; echo live-after-yield; [Console]::Out.Flush(); while (-not (Test-Path finish)) { Start-Sleep -Milliseconds 100 }; echo live-finished"
    } else {
        "while [ ! -e gate ]; do sleep 0.1; done; echo live-after-yield; while [ ! -e finish ]; do sleep 0.1; done; echo live-finished"
    };
    for mode in [TranscriptMode::Owned, TranscriptMode::Terminal] {
        let mut harness = Harness::start_with(
            vec![
                tool_events(
                    "exec_command",
                    &serde_json::json!({
                        "cmd": command, "yield_time_ms": 1
                    })
                    .to_string(),
                ),
                assistant_events("The command is in the background."),
                assistant_events("The background command has finished."),
            ],
            true,
            mode,
        );
        harness.type_and_submit("Run the command.");
        harness.pump_until_screen_shows("Yes, proceed");
        harness.key(KeyCode::Char('y'));
        harness.pump_until_screen_shows("The command is in the background.");
        harness.pump_until_turn_ends();
        std::fs::write(harness.home.path().join("project/gate"), "").unwrap();
        harness.pump_until("output after the tool returned", |harness| {
            has_output_row(&harness.screen(), "live-after-yield")
        });
        assert!(harness.transcript().contains("Running while"));
        std::fs::write(harness.home.path().join("project/finish"), "").unwrap();
        harness.pump_until("the background command's final output", |harness| {
            let transcript = harness.transcript();
            transcript.contains("Ran while") && has_output_row(&transcript, "live-finished")
        });
    }
}

#[test]
fn a_read_shows_its_path_and_text_live_and_replayed() {
    for mode in [TranscriptMode::Owned, TranscriptMode::Terminal] {
        let arguments = serde_json::json!({ "path": "notes.txt", "offset": 0, "maxBytes": null });
        let mut harness = Harness::start_with(
            vec![
                tool_events("read_file", &arguments.to_string()),
                assistant_events("Read them."),
            ],
            true,
            mode,
        );
        std::fs::write(
            harness.home.path().join("project").join("notes.txt"),
            "first line\nsecond line\n",
        )
        .unwrap();

        let session_id = harness.exchange("Read the notes.", "Read them.");
        harness.pump_until("the read's lines", |harness| {
            harness
                .transcript()
                .contains("• Read notes.txt (lines 1–2)")
        });
        assert_numbered(&harness);

        harness.type_and_submit("/new");
        harness.pump_until("no session", |harness| {
            harness.app.bridge.session_id().is_none()
        });
        harness.type_and_submit(&format!("/resume {}", session_id.value()));
        harness.pump_until("the resumed transcript", |harness| {
            harness.transcript().contains("Read them.")
        });
        let transcript = harness.transcript();
        assert!(
            transcript.contains("• Read notes.txt (lines 1–2)"),
            "{transcript}"
        );
        assert_numbered(&harness);
    }
}

/// The read's text, numbered, is what its entry shows expanded.
fn assert_numbered(harness: &Harness) {
    let expanded: Vec<String> = harness
        .app
        .transcript_cells
        .iter()
        .flat_map(|cell| cell.expanded_lines(super::WIDTH))
        .map(|line| {
            line.spans
                .iter()
                .map(|span| span.content.as_ref())
                .collect()
        })
        .collect();
    let at = expanded
        .iter()
        .position(|line| line.contains("1 first line"))
        .unwrap_or_else(|| panic!("{expanded:#?}"));
    assert_eq!(expanded[at + 1].trim(), "2 second line");
}

#[test]
fn many_finished_commands_fold_on_turn_completion_and_the_arrow_toggles() {
    use crate::agent_bridge::TurnUpdate;
    use hanafubuki_agent::{
        AgentExecutionProgressStatus, AgentMessageId, AgentToolCallDisplay, AgentToolDisplay,
    };

    for mode in [TranscriptMode::Owned, TranscriptMode::Terminal] {
        let mut h = Harness::streaming(mode);
        h.turn_update(TurnUpdate::Started);
        // Draw every completed call before the next one. The output exceeds the
        // scrollback tail before any final-answer phase is known.
        for n in 1..=12 {
            let id = format!("call-{n}");
            let command = format!("echo item-{n}");
            for update in [
                TurnUpdate::ToolStarted {
                    call_id: id.clone(),
                    name: "exec_command".into(),
                    subject: Some(command.clone()),
                    user_shell: false,
                    group: None,
                },
                TurnUpdate::ToolExecution {
                    call_id: id.clone(),
                    status: AgentExecutionProgressStatus::Running,
                    exit_code: None,
                },
                TurnUpdate::ToolCompleted {
                    call_id: id.clone(),
                    is_error: false,
                },
                TurnUpdate::ToolDisplayed {
                    call_id: id,
                    display: Some(AgentToolCallDisplay {
                        group: None,
                        subject: None,
                        display: Some(AgentToolDisplay::Command {
                            command,
                            cwd: None,
                            output: format!("item-{n}"),
                            exit_code: Some(0),
                            duration_millis: Some(100),
                            truncated: false,
                            styled: None,
                        }),
                    }),
                },
            ] {
                h.app.chat_widget.handle_turn_update(update);
            }
            h.pump_until_screen_shows(&format!("Ran echo item-{n}"));
        }
        let answer = AgentMessageId::new(13);
        h.turn_update(TurnUpdate::MessageDelta(answer, "Final result.".into()));
        h.turn_update(TurnUpdate::MessageCompleted(answer));
        assert!(!h.screen().contains("▸ Worked for"));
        h.turn_update(TurnUpdate::CompletedAnswer(answer, Default::default()));
        let folded = h.pump_until_screen_shows("▸ Worked for");
        assert!(!folded.contains("Ran echo"), "{folded}");
        h.click_on("▸ Worked for");
        h.pump_until_screen_shows("Ran echo");
        // In fullscreen the header can scroll above the viewport when expanded.
        if mode == TranscriptMode::Terminal {
            h.click_on("▾ Worked for");
            assert!(h.screen().contains("▸ Worked for"));
        }
    }
}

#[test]
fn a_folded_command_group_keeps_the_latest_command_in_its_line() {
    use crate::agent_bridge::TurnUpdate;
    let mut h = Harness::streaming(TranscriptMode::Owned);
    let mut preferences = h.app.chat_widget.preferences().clone();
    preferences.group_tool_calls = true;
    h.app.apply_preferences(preferences);
    h.turn_update(TurnUpdate::Started);
    for (index, command) in ["echo first", "echo second"].into_iter().enumerate() {
        h.turn_update(TurnUpdate::ToolStarted {
            call_id: format!("call-{index}"),
            name: "exec_command".into(),
            subject: Some(command.into()),
            user_shell: false,
            group: None,
        });
        h.pump_until_screen_shows(command);
    }
    let screen = h.screen();
    assert!(
        screen.contains("Running commands · 2 · 2 running"),
        "{screen}"
    );
    assert!(
        screen.contains("· echo second"),
        "the folded line names the newest command: {screen}"
    );
    assert!(!screen.contains("· echo first"), "{screen}");
}

#[test]
fn collecting_a_terminal_settles_the_command_that_started_it() {
    use crate::agent_bridge::TurnUpdate;
    use hanafubuki_agent::{
        AgentExecutionProgressStatus, AgentMessageId, AgentToolCallDisplay, AgentToolDisplay,
    };

    for (mode, code) in [(TranscriptMode::Owned, 0), (TranscriptMode::Terminal, 7)] {
        let mut h = Harness::start_with(vec![assistant_events("Ready.")], true, mode);
        h.type_and_submit("Start the session.");
        h.pump_until_screen_shows("Ready.");
        h.pump_until_turn_ends();
        let session = h.app.bridge.session_id().unwrap();
        let mut preferences = h.app.chat_widget.preferences().clone();
        preferences.group_tool_calls = true;
        h.app.apply_preferences(preferences);
        h.turn_update(TurnUpdate::Started);
        let display = |command: &str, exit_code: Option<i32>| {
            Some(AgentToolCallDisplay {
                group: None,
                subject: None,
                display: Some(AgentToolDisplay::Command {
                    command: command.into(),
                    cwd: None,
                    output: String::new(),
                    exit_code,
                    duration_millis: Some(100),
                    truncated: false,
                    styled: None,
                }),
            })
        };
        h.turn_update(TurnUpdate::ToolStarted {
            call_id: "original".into(),
            name: "exec_command".into(),
            subject: Some("run-tests".into()),
            user_shell: false,
            group: None,
        });
        h.turn_update(TurnUpdate::ToolExecution {
            call_id: "original".into(),
            status: AgentExecutionProgressStatus::Running,
            exit_code: None,
        });
        h.turn_update(TurnUpdate::ToolCompleted {
            call_id: "original".into(),
            is_error: false,
        });
        h.turn_update(TurnUpdate::ToolDisplayed {
            call_id: "original".into(),
            display: display("run-tests", None),
        });
        let answer = AgentMessageId::new(2);
        // An unrelated terminal finishes first, then two polls yield and the last one collects session 38.
        for (i, (id, exit)) in [(12, Some(0)), (38, None), (38, None), (38, Some(code))]
            .into_iter()
            .enumerate()
        {
            assert!(h.transcript().contains("Running commands · 1 · 1 running"));
            let call_id = format!("poll-{i}");
            h.turn_update(TurnUpdate::ToolStarted {
                call_id: call_id.clone(),
                name: "write_stdin".into(),
                subject: Some(format!("session {id}")),
                user_shell: false,
                group: None,
            });
            h.turn_update(TurnUpdate::ToolCompleted {
                call_id: call_id.clone(),
                is_error: false,
            });
            h.turn_update(TurnUpdate::ToolDisplayed {
                call_id: call_id.clone(),
                display: display("", exit),
            });
            if let Some(code) = exit {
                if id == 38 {
                    h.turn_update(TurnUpdate::MessageDelta(answer, "Finished polling.".into()));
                    h.turn_update(TurnUpdate::CompletedAnswer(answer, Default::default()));
                    assert!(!h.screen().contains("▸ Worked for"));
                }
                let origin = if id == 38 { "original" } else { "unrelated" };
                let event = serde_json::from_value(serde_json::json!({
                    "sessionId": session, "generation": 1, "sequence": i + 1,
                    "kind": {
                        "type": "execution_progress",
                        "callId": call_id,
                        "update": {"type": "execution_disposed", "executionId": id, "generation": 1},
                    },
                    "activity": {
                        "id": id, "revision": 3, "kind": "execution",
                        "phase": if code == 0 { "succeeded" } else { "failed" },
                        "presentation": {"action": "exec_command"},
                        "startedAt": 0, "updatedAt": 1,
                        "execution": {
                            "executionId": id, "generation": 1, "initiatingCallId": origin,
                            "status": "exited", "exitCode": code,
                        },
                    },
                })).unwrap();
                let update = h.app.bridge.event(event).unwrap();
                h.turn_update(update);
            }
        }
        let transcript = h.transcript();
        assert!(transcript.contains("Ran commands · 1"), "{transcript}");
        assert!(!transcript.contains("Running commands"), "{transcript}");
        let original = h
            .app
            .transcript_cells
            .iter()
            .find(|cell| cell.activity_ids().iter().any(|id| id == "tool:original"))
            .unwrap();
        assert!(original.transcript_animation_tick().is_none());
        if code != 0 {
            assert!(
                transcript.contains("Ran commands · 1 · 1 failed"),
                "{transcript}"
            );
        }
        h.unfold_tools();
        h.click_on("Ran commands");
        h.pump_until_screen_shows("▸ Ran run-tests");
        h.click_on("▸ Ran run-tests");
        let screen = h.pump_until_screen_shows("▾ Ran run-tests");
        assert!(
            screen.contains(if code == 0 { "✓" } else { "exit 7" }),
            "{screen}"
        );
    }
}

#[test]
fn hovering_and_opening_a_group_leaves_each_member_independently_collapsible() {
    use crate::app_event::AppEvent;
    use crate::history_cell::{new_tool_call, LiveCell};
    use hanafubuki_agent::AgentToolDisplay;
    use ratatui::crossterm::event::{KeyModifiers, MouseEvent, MouseEventKind};
    use ratatui::style::Modifier;

    for mode in [TranscriptMode::Terminal, TranscriptMode::Owned] {
        let mut h = Harness::streaming(mode);
        let read = |name: &str| {
            let mut cell = new_tool_call(name.into(), "read_file".into(), Some(name.into()))
                .with_grouping(true);
            cell.finish(
                name,
                AgentToolDisplay::FileRead {
                    path: name.into(),
                    start_line: Some(1),
                    text: format!("body-of-{name}"),
                    truncated: false,
                },
            );
            cell
        };
        let mut group = read("one");
        group.join(read("two"));
        h.send(AppEvent::InsertLiveEntry(LiveCell::new(group)));
        let (row, x) = h.find("Explored");
        let before = h.tui.terminal.previous_buffer()[(x, row)].style();
        let mouse = |column| {
            AppEvent::Mouse(MouseEvent {
                kind: MouseEventKind::Moved,
                row,
                column,
                modifiers: KeyModifiers::NONE,
            })
        };
        h.send(mouse(x));
        assert_ne!(h.tui.terminal.previous_buffer()[(x, row)].style(), before);
        h.send(mouse(super::WIDTH - 1));
        assert_eq!(h.tui.terminal.previous_buffer()[(x, row)].style(), before);

        h.click_on("Explored");
        let shown = h.screen();
        assert!(
            shown.contains("▸ Read one") && shown.contains("▸ Read two"),
            "{shown}"
        );
        assert!(!shown.contains("body-of-"), "{shown}");
        let (row, _) = h.find("Explored");
        assert!(
            (0..super::WIDTH).all(|col| !h.tui.terminal.previous_buffer()[(col, row)]
                .modifier
                .contains(Modifier::UNDERLINED))
        );

        h.click_on("▸ Read two");
        let shown = h.screen();
        assert!(
            shown.contains("body-of-two") && !shown.contains("body-of-one"),
            "{shown}"
        );
        h.click_on("Explored");
        h.click_on("Explored");
        assert!(!h.screen().contains("body-of-"));
        h.key(KeyCode::Down);
        h.key(KeyCode::Enter);
        h.app.draw(&mut h.tui).unwrap();
        let shown = h.screen();
        assert!(
            shown.contains("body-of-one") && !shown.contains("body-of-two"),
            "{shown}"
        );
    }
}
