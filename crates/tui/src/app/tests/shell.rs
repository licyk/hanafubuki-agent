//! `!command`s end to end over the standalone Agent: the command runs as a
//! turn that asks no model and shows as `You ran`, the next message's
//! request carries it, and a resumed session replays it; `!` alone says
//! how; Enter runs one during a turn and Tab queues it; a message
//! sent while one runs waits for it; Esc stops it. The commands are ones
//! every platform's default shell runs (`echo`, `sleep`: PowerShell on
//! Windows).

use std::time::Duration;

use hanafubuki_agent::test_support::{assistant_events, HOLD};
use ratatui::crossterm::event::KeyCode;

use super::{has_output_row, Harness};
use crate::transcript_mode::TranscriptMode;

impl Harness {
    /// The bodies of the requests the model was sent, oldest first.
    fn request_bodies(&self) -> Vec<String> {
        self.server
            .requests()
            .iter()
            .map(|request| String::from_utf8_lossy(&request.body).into_owned())
            .collect()
    }

    /// The process can report its exit before the handler checkpoints its
    /// result. Only the latter puts it in the held sample's follow-up.
    fn wait_for_inserted_commands(&mut self, row: &str, count: usize) {
        let id = self.app.bridge.session_id().unwrap();
        let agent = self.runtime.slot().agent().unwrap();
        self.pump_until("inserted commands shown and staged", |h| {
            h.screen().matches(row).count() == count
                && agent
                    .snapshot(id)
                    .unwrap()
                    .turn
                    .is_some_and(|t| t.pending_shell_call_ids.len() == count)
        });
    }
}

#[test]
fn a_shell_command_runs_without_the_model_and_the_next_message_carries_it() {
    let mut harness = Harness::start(vec![assistant_events("It printed the marker.")]);
    harness.type_draft("!echo tui-shell-marker");
    harness.pump_until_screen_shows("Shell mode · session sandbox");
    harness.key(KeyCode::Enter);
    harness.pump_until_screen_shows("You ran echo tui-shell-marker");
    harness.pump_until_turn_ends();
    harness.pump_until("its output", |harness| {
        has_output_row(&harness.screen(), "tui-shell-marker")
    });
    assert!(harness.request_bodies().is_empty(), "no model was asked");
    // The composer's history has it as typed.
    harness.key(KeyCode::Up);
    harness.pump_until_screen_shows("! echo tui-shell-marker");
    harness.key(KeyCode::Down);

    harness.type_and_submit("What did it print?");
    harness.pump_until_screen_shows("It printed the marker.");
    harness.pump_until_turn_ends();
    let bodies = harness.request_bodies();
    assert_eq!(bodies.len(), 1);
    assert!(
        bodies[0].contains("<user_shell_command>\\n<command>\\necho tui-shell-marker"),
        "{}",
        bodies[0]
    );

    harness.type_and_submit("/new");
    harness.pump_until("no session", |harness| {
        harness.app.bridge.session_id().is_none()
    });
    harness.type_and_submit("/resume");
    harness.wait_for_picker();
    harness.key(KeyCode::Enter);
    harness.pump_until("the resumed transcript", |harness| {
        harness.transcript().contains("It printed the marker.")
    });
    let transcript = harness.transcript();
    assert!(
        transcript.contains("• You ran echo tui-shell-marker"),
        "{transcript}"
    );
    assert!(
        has_output_row(&transcript, "tui-shell-marker"),
        "{transcript}"
    );
}

#[test]
fn a_bare_bang_says_how_and_enter_runs_a_command_alongside_the_model() {
    let mut harness = Harness::start_timed(
        vec![
            (
                [HOLD.as_bytes(), &assistant_events("Slow answer.")].concat(),
                Duration::ZERO,
            ),
            (assistant_events("Read injected result."), Duration::ZERO),
            (assistant_events("Both commands recorded."), Duration::ZERO),
        ],
        true,
        TranscriptMode::Terminal,
    );
    harness.type_and_submit("!");
    harness.pump_until_screen_shows("Prefix a command with ! to run it in the session workspace");

    harness.type_and_submit("Take your time.");
    harness.pump_until("the turn to run", |harness| {
        harness.app.chat_widget.is_task_running()
    });
    // A running turn can still be preparing its first model request.
    harness.pump_until("the model request to arrive", |harness| {
        !harness.server.requests().is_empty()
    });
    harness.type_draft("!echo queued-marker");
    harness.key(KeyCode::Tab);
    harness.pump_until_screen_shows("Queued follow-up inputs");
    harness.type_and_submit("!echo immediate-marker");
    harness.pump_until(
        "command output while the model request is pending",
        |harness| has_output_row(&harness.screen(), "immediate-marker"),
    );
    harness.wait_for_inserted_commands("You ran echo immediate-marker", 1);
    assert!(!has_output_row(&harness.screen(), "queued-marker"));
    assert!(harness.app.chat_widget.is_task_running());
    assert_eq!(harness.request_bodies().len(), 1);
    harness.server.hold.notify_one();
    harness.pump_until_screen_shows("You ran echo queued-marker");
    harness.pump_until_turn_ends();
    assert!(has_output_row(&harness.transcript(), "queued-marker"));
    let delivered = harness.request_bodies();
    assert_eq!(delivered.len(), 2);
    assert!(
        delivered[1].find("Slow answer.").unwrap()
            < delivered[1].find("<user_shell_command>").unwrap()
    );
    assert!(delivered[1].contains("echo immediate-marker"));
    assert!(!delivered[1].contains("echo queued-marker"));
    harness.type_and_submit("What ran?");
    harness.pump_until_screen_shows("Both commands recorded.");
    let bodies = harness.request_bodies();
    assert_eq!(bodies[2].matches("<user_shell_command>").count(), 2);
    assert!(bodies[2].contains("echo queued-marker"));
}

#[test]
fn a_message_waits_for_the_command_and_esc_stops_one() {
    let mut harness = Harness::start(vec![assistant_events("After the command.")]);
    harness.type_and_submit(gated_command());
    harness.pump_until("the command to run", |harness| {
        harness.app.chat_widget.is_task_running()
    });
    // It reads no messages: this one waits, then starts its own turn.
    harness.type_and_submit("And now?");
    harness.pump_until_screen_shows("Queued follow-up inputs");
    release_commands(&harness);
    harness.pump_until_screen_shows("After the command.");
    harness.pump_until_turn_ends();
    let transcript = harness.transcript();
    assert!(transcript.contains("You ran echo gated"), "{transcript}");
    let bodies = harness.request_bodies();
    assert!(bodies[0].contains("<user_shell_command>"), "{}", bodies[0]);

    // Longer than the harness's wait: only Esc ends it in time.
    harness.type_and_submit("!sleep 120");
    harness.pump_until_screen_shows("Running sleep 120");
    // Esc interrupts a running turn, and the row is drawn from the call's
    // start: the turn must have begun before the key means this one.
    harness.pump_until("the command's turn to start", |harness| {
        harness.app.chat_widget.is_task_running()
    });
    harness.key(KeyCode::Esc);
    harness.pump_until_turn_ends();
    harness.pump_until_transcript_shows("You ran sleep 120");
    let transcript = harness.transcript();
    assert!(transcript.contains("You ran sleep 120"), "{transcript}");
    assert!(
        !transcript.contains("tell the model what to do differently"),
        "{transcript}"
    );
}

#[test]
fn an_active_shell_command_can_be_interrupted_after_the_model_answers() {
    let mut harness = Harness::start(vec![[
        HOLD.as_bytes(),
        &assistant_events("Finished sampling."),
    ]
    .concat()]);
    harness.type_and_submit("Wait for me.");
    harness.pump_until("the model request", |harness| {
        !harness.server.requests().is_empty()
    });
    harness.type_and_submit("!sleep 120");
    harness.pump_until_screen_shows("Running sleep 120");
    harness.pump_until("the command's turn to start", |harness| {
        harness.app.chat_widget.is_task_running()
    });
    harness.server.hold.notify_one();
    harness.pump_until_screen_shows("Finished sampling.");
    assert!(harness.app.chat_widget.is_task_running());
    harness.key(KeyCode::Esc);
    harness.pump_until_turn_ends();
    assert_eq!(harness.request_bodies().len(), 1);
}

fn gated_command() -> &'static str {
    if cfg!(windows) {
        "!echo gated; while (-not (Test-Path proceed)) { Start-Sleep -Milliseconds 100 }"
    } else {
        "!echo gated; while [ ! -e proceed ]; do sleep 0.1; done"
    }
}

fn release_commands(h: &Harness) {
    std::fs::write(h.home.path().join("project/proceed"), "").unwrap();
}

#[test]
fn reopening_an_independent_command_reuses_the_live_row_and_waits_to_send() {
    let mut h = Harness::owned(vec![assistant_events("First command ended.")]);
    h.type_and_submit(gated_command());
    h.pump_until_screen_shows("Running echo gated");
    let id = h.app.bridge.session_id().unwrap();
    let opened = h.app.bridge.open(id).unwrap();
    assert!(opened.commands.standalone);
    assert_eq!(opened.commands.calls.len(), 1);
    let update = h
        .app
        .bridge
        .reply(crate::agent_bridge::AgentReply::SessionOpened(Box::new(
            opened,
        )))
        .unwrap();
    h.app.show_update(update);
    h.pump_until_screen_shows("Running echo gated");
    h.type_and_submit("Please continue");
    h.pump_until_screen_shows("Queued follow-up inputs");
    assert!(h.request_bodies().is_empty());
    release_commands(&h);
    h.pump_until_screen_shows("First command ended.");
    h.pump_until_turn_ends();
    let text = h.transcript();
    assert_eq!(text.matches("You ran echo gated").count(), 1, "{text}");
    assert!(!text.contains("Running echo gated"));
    assert_eq!(h.request_bodies().len(), 1);
}

#[test]
fn two_identical_insertions_survive_reopening_and_finish_separately() {
    let mut h = Harness::owned(vec![
        [HOLD.as_bytes(), &assistant_events("Held response.")].concat(),
        assistant_events("Received both results."),
    ]);
    h.type_and_submit("Stay here");
    h.pump_until("the held sampling request", |h| {
        !h.server.requests().is_empty()
    });
    for _ in 0..2 {
        h.type_and_submit(gated_command());
    }
    h.pump_until("both insertions", |h| {
        h.screen().matches("Running echo gated").count() == 2
    });
    let id = h.app.bridge.session_id().unwrap();
    let opened = h.app.bridge.open(id).unwrap();
    assert!(!opened.commands.standalone);
    assert_eq!(opened.commands.calls.len(), 2);
    assert_ne!(opened.commands.calls[0].id, opened.commands.calls[1].id);
    let update = h
        .app
        .bridge
        .reply(crate::agent_bridge::AgentReply::SessionOpened(Box::new(
            opened,
        )))
        .unwrap();
    h.app.show_update(update);
    release_commands(&h);
    h.wait_for_inserted_commands("You ran echo gated", 2);
    assert!(!h.screen().contains("Running echo gated"));
    let opened = h.app.bridge.open(id).unwrap();
    assert!(opened.commands.calls.is_empty());
    let update = h
        .app
        .bridge
        .reply(crate::agent_bridge::AgentReply::SessionOpened(Box::new(
            opened,
        )))
        .unwrap();
    h.app.show_update(update);
    h.pump_until("both committed results after reconnect", |h| {
        h.screen().matches("You ran echo gated").count() == 2
    });
    h.server.hold.notify_one();
    h.pump_until_screen_shows("Received both results.");
    h.pump_until_turn_ends();
    let bodies = h.request_bodies();
    assert_eq!(bodies.len(), 2);
    assert_eq!(bodies[1].matches("<user_shell_command>").count(), 2);
    assert_eq!(h.transcript().matches("You ran echo gated").count(), 2);
}

#[test]
fn a_late_result_after_the_answer_only_reaches_the_next_turn() {
    let mut h = Harness::owned(vec![
        [HOLD.as_bytes(), &assistant_events("Already done.")].concat(),
        assistant_events("Saw late result."),
    ]);
    h.type_and_submit("Run the model");
    h.pump_until("waiting model", |h| !h.server.requests().is_empty());
    h.type_and_submit(gated_command());
    h.pump_until_screen_shows("Running echo gated");
    h.server.hold.notify_one();
    h.pump_until_screen_shows("Already done.");
    h.pump_until("the turn to close command admission", |h| {
        hanafubuki_agent::test_support::waiting_for_user_commands(
            &h.runtime.slot().agent().unwrap(),
            h.app.bridge.session_id().unwrap(),
        )
    });
    release_commands(&h);
    h.pump_until_turn_ends();
    assert_eq!(h.request_bodies().len(), 1);
    h.type_and_submit("Check again");
    h.pump_until_screen_shows("Saw late result.");
    assert_eq!(
        h.request_bodies()[1]
            .matches("<user_shell_command>")
            .count(),
        1
    );
}

#[test]
fn a_cancelled_request_keeps_the_finished_command_without_sampling_again() {
    let mut h = Harness::owned(vec![
        [HOLD.as_bytes(), &assistant_events("Never sampled.")].concat()
    ]);
    h.type_and_submit("Wait");
    h.pump_until("waiting model", |h| !h.server.requests().is_empty());
    h.type_and_submit("!echo before-cancel");
    h.pump_until_screen_shows("You ran echo before-cancel");
    h.key(KeyCode::Esc);
    h.pump_until_turn_ends();
    assert_eq!(h.request_bodies().len(), 1);
    let opened = h
        .app
        .bridge
        .open(h.app.bridge.session_id().unwrap())
        .unwrap();
    assert_eq!(
        opened
            .transcript
            .iter()
            .filter(|item| matches!(
                item,
                crate::agent_bridge::ReplayedItem::UserShellCommand { .. }
            ))
            .count(),
        1
    );
}

#[test]
fn a_nonzero_insertion_uses_the_models_tool_follow_up() {
    let mut h = Harness::owned(vec![
        [HOLD.as_bytes(), &super::command_call("echo from-model")].concat(),
        assistant_events("Both calls settled."),
    ]);
    h.type_and_submit("Check the command.");
    h.pump_until("waiting model", |h| !h.server.requests().is_empty());
    h.type_and_submit("!echo failing-insertion; exit 3");
    h.wait_for_inserted_commands("You ran echo failing-insertion", 1);
    h.server.hold.notify_one();
    h.pump_until_screen_shows("Yes, proceed");
    h.key(KeyCode::Char('y'));
    h.pump_until_screen_shows("Both calls settled.");
    h.pump_until_turn_ends();
    let bodies = h.request_bodies();
    assert_eq!(bodies.len(), 2);
    let follow_up = &bodies[1];
    assert_eq!(follow_up.matches("<user_shell_command>").count(), 1);
    assert!(
        follow_up.find("function_call_output").unwrap()
            < follow_up.find("<user_shell_command>").unwrap()
    );
    assert!(follow_up.contains("failing-insertion; exit 3"));
}
