use std::time::Duration;

use hanafubuki_agent::test_support::{assistant_events, queue_wake_event, tool_calls_events};
use hanafubuki_agent::{AgentSessionId, AgentSubagentWake, AgentWakeSource, AgentWakeState};
use ratatui::crossterm::event::{KeyCode, KeyModifiers};

use super::{subagents::spawn_and_wait, Harness};
use crate::transcript_mode::TranscriptMode;

#[test]
fn a_forked_agents_task_skips_inherited_messages_across_transcript_pages() {
    let assigned = "Inspect the child-specific API.";
    let spawn =
        serde_json::json!({"task_name":"forked_worker","message":assigned,"fork_turns":"all"})
            .to_string();
    let mut responses = (0..33)
        .map(|index| assistant_events(&format!("Inherited answer {index}.")))
        .collect::<Vec<_>>();
    responses.extend([
        tool_calls_events(&[
            ("call-spawn", "spawn_agent", &spawn),
            ("call-wait", "wait_agent", r#"{"timeout_ms":30000}"#),
        ]),
        assistant_events("The API is consistent."),
        assistant_events("The inherited worker finished."),
    ]);
    let mut harness = Harness::owned(responses);
    for index in 0..33 {
        harness.answered(
            &format!("Inherited request {index}"),
            &format!("Inherited answer {index}."),
        );
    }
    harness.answered(
        "Delegate with inherited history",
        "The inherited worker finished.",
    );
    harness.type_and_submit("/tasks");
    harness.pump_until_screen_shows("Background tasks");
    let screen = harness.pump_until_screen_shows(assigned);
    assert!(!screen.contains("Inherited request 0"), "{screen}");
}

#[test]
fn task_manager_closes_a_terminal_and_wakes_its_owner() {
    for mode in [TranscriptMode::Terminal, TranscriptMode::Owned] {
        let command = if cfg!(windows) {
            "1..7|%{\"row-$_\"}; while (-not (Test-Path gate)) { Start-Sleep -Milliseconds 100 }"
        } else {
            "for i in 1 2 3 4 5 6 7; do echo row-$i; done; while [ ! -e gate ]; do sleep 0.1; done"
        };
        let arguments = serde_json::json!({"cmd":command,"yield_time_ms":500}).to_string();
        let mut harness = Harness::start_with(
            vec![
                assistant_events("Ready."),
                tool_calls_events(&[("call-background", "exec_command", &arguments)]),
                assistant_events("The terminal is running."),
                assistant_events("The terminal was stopped."),
            ],
            true,
            mode,
        );
        let root = harness.answered("Start", "Ready.");
        let agent = harness.runtime.slot().agent().unwrap();
        agent
            .set_session_permission_mode(root, hanafubuki_agent::AgentPermissionMode::FullAccess)
            .unwrap();
        agent
            .set_session_sandbox_mode(root, hanafubuki_agent::AgentSandboxMode::FullAccess)
            .unwrap();
        harness.answered("Start the background command", "The terminal is running.");
        harness.type_and_submit("/tasks");
        harness.pump_until_screen_shows("Wake on");
        harness.pump_until_screen_shows("View output");
        harness.click_on("View output");
        harness.pump_until_screen_shows("Following output");
        harness.pump_until("the output page has replaced the preview", |h| {
            let screen = h.screen();
            screen.contains("row-7") && !screen.contains("View output") && !screen.contains('│')
        });
        let output = harness.screen();
        assert!(
            output.contains("row-1") && output.contains("Following output"),
            "{output}"
        );
        harness.key(KeyCode::Char('x'));
        harness.pump_until_screen_shows("Stop terminal #");
        harness.send(crate::app_event::AppEvent::Paste("y".into()));
        assert!(harness.app.chat_widget.composer_text().is_empty());
        harness.key(KeyCode::Esc);
        harness.pump_until_screen_shows("Following output");
        harness.key(KeyCode::Esc);
        harness.pump_until_screen_shows("View output");
        harness.key(KeyCode::Char('x'));
        harness.pump_until_screen_shows("Stop terminal #");
        harness.key(KeyCode::Char('y'));
        harness.pump_until("the terminal is disposed", |_| {
            agent.list_background_terminals(root).unwrap().is_empty()
        });
        harness.pump_until_screen_shows("Terminals (0)");
        harness.pump_until("the terminal details to slide away", |h| {
            !h.screen().contains(command)
        });
        harness.key(KeyCode::Esc);
        harness.pump_until("the terminal's wake answer", |h| {
            h.transcript().contains("The terminal was stopped.")
        });
    }
}

#[test]
fn task_manager_closes_an_agent_and_its_parent_receives_the_update() {
    for mode in [TranscriptMode::Terminal, TranscriptMode::Owned] {
        let mut harness = Harness::start_with(
            vec![
                spawn_and_wait("Count the files."),
                assistant_events("Twelve files."),
                assistant_events("There are twelve."),
                assistant_events("The worker was closed."),
            ],
            true,
            mode,
        );
        let root = harness.answered("Delegate the count.", "There are twelve.");
        harness.key_with(KeyCode::Char('x'), KeyModifiers::CONTROL);
        harness.key(KeyCode::Char('t'));
        harness.pump_until_screen_shows("counter");
        harness.key(KeyCode::Char('x'));
        harness.pump_until_screen_shows("Close counter?");
        harness.key(KeyCode::Enter);
        harness.app.draw(&mut harness.tui).unwrap();
        assert!(!harness.screen().contains("Confirm"));
        harness.key(KeyCode::Char('x'));
        harness.key(KeyCode::Char('y'));
        harness.pump_until_screen_shows("Closed");
        harness.key(KeyCode::Esc);
        harness.pump_until("the parent's wake answer", |h| {
            h.transcript().contains("The worker was closed.")
        });
        assert_eq!(harness.app.bridge.session_id(), Some(root));
        assert!(harness.transcript().contains("Background updates"));
    }
}

#[test]
fn reopening_tasks_discards_the_previous_pages_late_response() {
    use crate::{app::WorkspaceEvent, app_event::AppEvent, tasks::TasksEvent};
    let mut h = Harness::owned(vec![assistant_events("Ready.")]);
    h.answered("Start", "Ready.");
    h.type_and_submit("/tasks");
    h.pump_until_screen_shows("Background tasks");
    let page = h.app.workspace.tasks.as_ref().unwrap().page;
    h.key(KeyCode::Esc);
    h.type_and_submit("/tasks");
    h.pump_until_screen_shows("Wake on");
    let event = TasksEvent::Read {
        page,
        result: Err("stale snapshot".into()),
    };
    assert!(h.app.handle_event(
        &mut h.tui,
        AppEvent::Workspace(WorkspaceEvent::Tasks(Box::new(event)))
    ));
    let tasks = h.app.workspace.tasks.as_ref().unwrap();
    assert_ne!(tasks.page, page);
    assert!(tasks.error.is_none());
}

#[test]
fn task_manager_resumes_a_paused_wake_in_both_transcript_modes() {
    for mode in [TranscriptMode::Terminal, TranscriptMode::Owned] {
        let mut harness = Harness::start_timed(
            vec![
                (assistant_events("Ready."), Duration::ZERO),
                (
                    assistant_events("This answer was interrupted."),
                    Duration::from_secs(5),
                ),
                (
                    assistant_events("The queued update was read."),
                    Duration::ZERO,
                ),
            ],
            true,
            mode,
        );
        let root = harness.answered("Start", "Ready.");
        harness.type_and_submit("Keep working");
        // The interrupt needs the interface to have seen the turn start: the
        // second request alone does not say the admitted turn reached it.
        harness.pump_until("the delayed model call", |h| {
            h.server.requests().len() >= 2 && h.app.chat_widget.is_task_running()
        });
        harness.key(KeyCode::Esc);
        harness.pump_until_turn_ends();
        let agent = harness.runtime.slot().agent().unwrap();
        assert!(matches!(
            agent.background_status(root).unwrap().wake,
            AgentWakeState::Paused { .. }
        ));
        let worker = agent.clone();
        agent
            .runtime()
            .block_on(async move {
                queue_wake_event(
                    &worker,
                    root,
                    AgentWakeSource::Subagent {
                        session_id: AgentSessionId::new(999),
                        name: "reported task".into(),
                        event: AgentSubagentWake::Message {
                            text: "Ready to resume.".into(),
                        },
                    },
                )
                .await
            })
            .unwrap()
            .unwrap();
        harness.type_and_submit("/tasks");
        harness.pump_until_screen_shows("Wakes paused");
        harness.key(KeyCode::Char('r'));
        harness.pump_until_screen_shows("Wake on");
        harness.key(KeyCode::Esc);
        harness.pump_until("the resumed answer", |h| {
            h.transcript().contains("The queued update was read.")
        });
        assert_eq!(
            agent.background_status(root).unwrap().pending_wake_events,
            0
        );
    }
}

#[test]
fn task_help_owns_escape_and_hover_while_the_main_agent_is_working() {
    use crate::app_event::AppEvent;
    use hanafubuki_agent::test_support::HOLD;
    use ratatui::crossterm::event::{MouseEvent, MouseEventKind};

    for mode in [TranscriptMode::Terminal, TranscriptMode::Owned] {
        let mut h = Harness::start_with(
            vec![[HOLD.as_bytes(), &assistant_events("Uninterrupted.")].concat()],
            true,
            mode,
        );
        h.type_and_submit("Wait for me");
        h.pump_until("the pending model call", |h| {
            !h.server.requests().is_empty()
        });
        h.type_and_submit("/tasks");
        h.pump_until_screen_shows("Wake on");
        let (row, column) = h.find("? help");
        let before = h.tui.terminal.previous_buffer()[(column, row)].style();
        h.send(AppEvent::Mouse(MouseEvent {
            kind: MouseEventKind::Moved,
            row,
            column,
            modifiers: KeyModifiers::NONE,
        }));
        assert_ne!(
            h.tui.terminal.previous_buffer()[(column, row)].style(),
            before
        );
        h.click_on("? help");
        h.pump_until_screen_shows("esc close help");
        h.send(AppEvent::Paste("ignored by task help".into()));
        assert!(h.app.chat_widget.composer_text().is_empty());
        h.key(KeyCode::Esc);
        h.pump_until_screen_shows("Background tasks");
        assert!(h.app.workspace.tasks.is_some());
        assert!(h.app.chat_widget.is_task_running());
        h.key(KeyCode::Esc);
        assert!(h.app.workspace.tasks.is_none());
        assert!(h.app.chat_widget.is_task_running());
        h.server.hold.notify_one();
        h.pump_until_screen_shows("Uninterrupted.");
        h.pump_until_turn_ends();
    }
}

#[test]
fn a_side_terminal_is_accessible_here_and_from_the_parent_even_while_hidden() {
    for mode in [TranscriptMode::Terminal, TranscriptMode::Owned] {
        let command = if cfg!(windows) {
            "Write-Output owned-side-output; while (-not (Test-Path gate)) { Start-Sleep -Milliseconds 100 }"
        } else {
            "echo owned-side-output; while [ ! -e gate ]; do sleep 0.1; done"
        };
        let args = serde_json::json!({"cmd":command,"yield_time_ms":500}).to_string();
        let mut h = Harness::start_with(
            vec![
                assistant_events("Parent ready."),
                tool_calls_events(&[("call-side", "exec_command", &args)]),
                assistant_events("Side running."),
                assistant_events("Stopped."),
            ],
            true,
            mode,
        );
        let root = h.answered("Start", "Parent ready.");
        h.type_and_submit("/side");
        h.pump_until("a focused side chat", |h| {
            h.app.active_sidebar_chat().is_some()
        });
        let side = h.app.bridge.session_id().unwrap();
        let agent = h.runtime.slot().agent().unwrap();
        agent
            .set_session_permission_mode(side, hanafubuki_agent::AgentPermissionMode::FullAccess)
            .unwrap();
        agent
            .set_session_sandbox_mode(side, hanafubuki_agent::AgentSandboxMode::FullAccess)
            .unwrap();
        h.exchange("Start it", "Side running.");
        h.type_and_submit("/tasks");
        h.pump_until_screen_shows(&format!("Side chat #{side}"));
        assert_eq!(h.app.workspace.tasks.as_ref().unwrap().root, side);
        h.key(KeyCode::Esc);
        h.pump_until("leave tasks", |h| h.app.workspace.tasks.is_none());
        h.app.hide_sidebar(&mut h.tui);
        assert_eq!(h.app.bridge.session_id(), Some(root));
        h.type_and_submit("/tasks");
        h.pump_until_screen_shows("Terminals (1)");
        h.pump_until_screen_shows(&format!("Side chat #{side}"));
        assert_eq!(h.app.workspace.tasks.as_ref().unwrap().root, root);
        h.pump_until_screen_shows("View output");
        h.click_on("View output");
        h.pump_until_screen_shows("Following output");
        h.pump_until_screen_shows("owned-side-output");
        h.key(KeyCode::Esc);
        h.pump_until_screen_shows("View output");
        h.key(KeyCode::Char('X'));
        h.pump_until_screen_shows("Stop the listed terminal?");
        h.key(KeyCode::Char('y'));
        h.pump_until("the side terminal is disposed", |_| {
            agent.list_background_terminals(side).unwrap().is_empty()
        });
        h.pump_until_screen_shows("Terminals (0)");
        assert_eq!(agent.snapshot(root).unwrap().pending_wake_events, 0);
    }
}
