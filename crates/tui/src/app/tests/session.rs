//! Starting a session, resuming one and replaying what it holds: the first
//! message, approvals, /status, /mode, the resume picker's replay of
//! answers, tool calls and thoughts, and the owned transcript's earlier
//! pages.

use super::*;
use crate::transcript_view::TranscriptHistoryState;
use hanafubuki_agent::AgentSessionMode;

#[test]
fn the_interface_starts_without_a_session_and_the_first_message_creates_it() {
    let mut harness = Harness::start(vec![assistant_events("The answer is 42.")]);
    // The header names the model a session will get.
    harness.pump_until_screen_shows("fixture-model");
    assert_eq!(harness.app.bridge.session_id(), None);
    harness.type_and_submit("What is the answer?");
    harness.pump_until_screen_shows("The answer is 42.");
    let session_id = harness.app.bridge.session_id().unwrap();
    let agent = harness.runtime.slot().agent().unwrap();
    assert_eq!(agent.snapshot(session_id).unwrap().model, "fixture-model");
}

#[test]
fn a_submitted_prompt_renders_the_models_answer() {
    let mut harness = Harness::start(vec![assistant_events("The answer is 42.")]);
    harness.type_and_submit("What is the answer?");
    let screen = harness.pump_until_screen_shows("The answer is 42.");
    assert!(screen.contains("› What is the answer?"), "{screen}");
    assert!(screen.contains("model:"), "{screen}");
    assert_eq!(harness.server.requests().len(), 1);
}

#[test]
fn an_approved_command_runs_and_the_turn_completes() {
    let mut harness = Harness::start(vec![
        command_call("echo approved-output"),
        assistant_events("The command ran."),
    ]);
    harness.type_and_submit("Run the command.");
    harness.pump_until_screen_shows("Yes, proceed");
    harness.key(KeyCode::Char('y'));
    harness.pump_until_screen_shows("The command ran.");
    harness.unfold_tools();
    // What the call shows is read once it finished, off the app loop.
    harness.pump_until("the output", |harness| {
        has_output_row(&harness.screen(), "approved-output")
    });
    assert!(harness.screen().contains("• Ran echo approved-output"));
}

#[test]
fn status_reports_the_session_through_the_facade() {
    let mut harness = Harness::start(Vec::new());
    harness.type_and_submit("/status");
    let screen = harness.pump_until_screen_shows("Overview");
    assert!(screen.contains("fixture-model"), "{screen}");
    assert!(screen.contains("Fixture Provider"), "{screen}");
    harness.key(KeyCode::Tab);
    let screen = harness.pump_until_screen_shows("Permissions:");
    assert!(!harness.transcript().contains("Permissions:"));
    assert!(screen.contains("manual"), "{screen}");
    assert!(screen.contains("project"), "{screen}");
}

#[test]
fn mode_switches_the_session_to_plan_mode() {
    let mut harness = Harness::start(Vec::new());
    harness.type_and_submit("/mode");
    harness.pump_until_screen_shows("Select Mode");
    harness.key(KeyCode::Down);
    harness.key(KeyCode::Enter);
    harness.pump_until_screen_shows("Mode set to plan");
    let agent = harness.runtime.slot().agent().unwrap();
    let session = agent
        .snapshot(harness.app.bridge.session_id().unwrap())
        .unwrap();
    assert_eq!(session.mode, AgentSessionMode::Plan);
}

#[test]
fn a_finished_session_is_resumed_from_the_picker_and_its_transcript_replayed() {
    let mut harness = Harness::start(vec![assistant_events("The answer is 42.")]);
    harness.type_and_submit("What is the answer?");
    harness.pump_until_screen_shows("The answer is 42.");
    harness.pump_until_turn_ends();
    let finished = harness.app.bridge.session_id();

    harness.type_and_submit("/new");
    harness.pump_until("no session", |harness| {
        harness.app.bridge.session_id().is_none()
    });
    assert!(!harness.transcript().contains("The answer is 42."));

    harness.type_and_submit("/resume");
    let picker = harness.wait_for_picker();
    // `/new` created no session, so only the finished one is listed.
    assert!(picker.contains("What is the answer?"), "{picker}");
    harness.key(KeyCode::Enter);
    harness.pump_until("the resumed transcript", |harness| {
        harness.transcript().contains("The answer is 42.")
    });
    assert_eq!(harness.app.bridge.session_id(), finished);
    let transcript = harness.transcript();
    assert!(transcript.contains("› What is the answer?"), "{transcript}");
    assert!(transcript.contains("model:"), "{transcript}");
}

#[test]
fn a_resumed_session_replays_its_tool_calls_with_their_output() {
    let mut harness = Harness::start(vec![
        command_call("echo replayed-output"),
        assistant_events("The command ran."),
    ]);
    harness.type_and_submit("Run the command.");
    harness.pump_until_screen_shows("Yes, proceed");
    harness.key(KeyCode::Char('y'));
    harness.pump_until_screen_shows("The command ran.");
    harness.pump_until_turn_ends();

    harness.type_and_submit("/new");
    harness.pump_until("no session", |harness| {
        harness.app.bridge.session_id().is_none()
    });
    harness.type_and_submit("/resume");
    let picker = harness.wait_for_picker();
    assert!(picker.contains("Run the command."), "{picker}");
    harness.key(KeyCode::Enter);
    harness.pump_until("the resumed transcript", |harness| {
        harness.transcript().contains("The command ran.")
    });
    let transcript = harness.transcript();
    assert!(
        transcript.contains("• Ran echo replayed-output"),
        "{transcript}"
    );
    assert!(
        has_output_row(&transcript, "replayed-output"),
        "{transcript}"
    );
}

#[test]
fn a_thinking_turn_writes_its_thought_before_the_answer_and_the_pager_shows_the_text() {
    let mut harness = Harness::start(vec![reasoning_answer_events(
        "Weighing the **question**.",
        "The answer is 42.",
    )]);
    harness.type_and_submit("What is the answer?");
    harness.pump_until_screen_shows("The answer is 42.");
    harness.pump_until_turn_ends();
    let screen = harness.pump_until_screen_shows("▸ Worked for");
    assert!(screen.find("▸ Worked for").unwrap() < screen.find("The answer is 42.").unwrap());
    assert!(!screen.contains("Weighing the question."), "{screen}");
    // The transcript opens compact; a second Ctrl-T shows the details.
    harness.key_with(KeyCode::Char('t'), KeyModifiers::CONTROL);
    let pager = harness.pump_until_screen_shows("T R A N S C R I P T");
    assert!(pager.contains("▸ Worked for"), "{pager}");
    assert!(!pager.contains("Weighing the question."), "{pager}");
    harness.key_with(KeyCode::Char('t'), KeyModifiers::CONTROL);
    harness.pump_until_screen_shows("Weighing the question.");
}

#[test]
fn a_resumed_session_replays_its_thinking() {
    let mut harness = Harness::start(vec![reasoning_answer_events(
        "Weighing the question.",
        "The answer is 42.",
    )]);
    harness.type_and_submit("What is the answer?");
    harness.pump_until_screen_shows("The answer is 42.");
    harness.pump_until_turn_ends();

    harness.type_and_submit("/new");
    harness.pump_until("no session", |harness| {
        harness.app.bridge.session_id().is_none()
    });
    harness.type_and_submit("/resume");
    harness.wait_for_picker();
    harness.key(KeyCode::Enter);
    harness.pump_until("the resumed transcript", |harness| {
        harness.transcript().contains("The answer is 42.")
    });
    let transcript = harness.transcript();
    let thought = transcript.find("• Thought ·").expect(&transcript);
    assert!(
        thought < transcript.find("The answer is 42.").unwrap(),
        "{transcript}"
    );
    // Named by its history item, not by the run's reasoning id.
    let ids: Vec<String> = harness
        .app
        .transcript_cells
        .iter()
        .flat_map(|cell| cell.activity_ids())
        .filter(|id| id.starts_with("thinking:"))
        .collect();
    assert_eq!(ids.len(), 1, "{ids:?}");
    assert!(ids[0].starts_with("thinking:h"), "{ids:?}");
}

#[test]
fn each_step_writes_its_thought_before_its_call_or_answer() {
    for mode in [TranscriptMode::Terminal, TranscriptMode::Owned] {
        let mut harness = Harness::start_with(
            vec![
                reasoning_tool_events(
                    "Run it first.",
                    "exec_command",
                    &command_arguments("echo thought-output"),
                ),
                reasoning_answer_events("It ran.", "The command ran."),
            ],
            true,
            mode,
        );
        harness.type_and_submit("Run the command.");
        harness.pump_until_screen_shows("Yes, proceed");
        harness.key(KeyCode::Char('y'));
        harness.pump_until_screen_shows("The command ran.");
        harness.pump_until_turn_ends();
        let transcript = harness.transcript();
        let order = [
            "• Thought ·",
            "echo thought-output",
            "• Thought ·",
            "The command ran.",
        ];
        let mut from = 0;
        for text in order {
            let at = transcript[from..]
                .find(text)
                .unwrap_or_else(|| panic!("{text:?} not in order:\n{transcript}"));
            from += at + text.len();
        }
    }
}

#[test]
fn a_resumed_session_loads_its_earlier_pages_into_the_owned_transcript() {
    let mut harness = Harness::owned(vec![
        assistant_events("First answer."),
        assistant_events("Second answer."),
        assistant_events("Third answer."),
    ]);
    for (question, answer) in [
        ("First?", "First answer."),
        ("Second?", "Second answer."),
        ("Third?", "Third answer."),
    ] {
        harness.type_and_submit(question);
        harness.pump_until_screen_shows(answer);
        harness.pump_until_turn_ends();
    }
    let finished = harness.app.bridge.session_id();
    harness.type_and_submit("/new");
    harness.pump_until("no session", |harness| {
        harness.app.bridge.session_id().is_none()
    });

    // Each page holds two items: the latest exchange, then the earlier
    // ones as the view, which has room for them, asks for them.
    harness.app.bridge.set_page_size(2);
    harness.type_and_submit("/resume");
    harness.wait_for_picker();
    harness.key(KeyCode::Enter);
    harness.pump_until("every page", |harness| {
        let transcript = harness.transcript();
        harness.app.transcript_view.history == TranscriptHistoryState::Complete
            && transcript.contains("First answer.")
            && transcript.contains("Third answer.")
    });
    assert_eq!(harness.app.bridge.session_id(), finished);
    let transcript = harness.transcript();
    assert!(!transcript.contains("Earlier messages"), "{transcript}");
    let mut from = transcript.find("model:").expect(&transcript);
    for text in [
        "First?",
        "First answer.",
        "Second?",
        "Second answer.",
        "Third?",
        "Third answer.",
    ] {
        let at = transcript[from..]
            .find(text)
            .unwrap_or_else(|| panic!("{text:?} not in order:\n{transcript}"));
        from += at + text.len();
    }
}
