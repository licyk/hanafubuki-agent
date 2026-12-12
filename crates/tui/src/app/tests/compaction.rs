//! Context compactions in the conversation, end to end: every install shows
//! one "Context compacted" cell, whether `/compact` asked for it or a turn
//! took it from the background, and a resumed session replays it once;
//! `/status` shows a compaction running in the background; a failed one
//! shows a warning when a turn ran it, and `/compact`'s reply otherwise; a
//! window learned from the Provider's refusal is said once, before the
//! compaction it leads to.

use std::time::Duration;

use hanafubuki_agent::test_support::{assistant_events, tool_events, with_input_tokens};
use hanafubuki_agent::{
    AgentBackgroundCompactionState, AgentCompactionSettings, AgentCompactionStrategy,
    AgentSettingsPatch,
};
use ratatui::crossterm::event::KeyCode;

use super::Harness;
use crate::transcript_mode::TranscriptMode;

const COMPACTED: &str = "Context compacted";
const FIRST_ANSWER: &str = "The first answer is long. ";

/// Run explicitly against a local Hoshimi instance using its real provider.
#[test]
#[ignore = "requires HOSHIMI_COMPACTION_TEST_URL and a logged-in qodercli-cn provider"]
fn live_hoshimi_compaction_continues_and_restarts() {
    use ratatui::crossterm::event::KeyCode;

    let url = std::env::var("HOSHIMI_COMPACTION_TEST_URL").unwrap();
    let configure = |config: &hanafubuki_agent::AgentConfig| {
        config
            .set_user_value("permissionMode", "full_access")
            .unwrap();
        config
            .mutate_providers(config.providers().unwrap().revision, |registry| {
                registry.providers[0].base_url = url.clone();
                registry.model_policy.model = "qodercli-cn/DeepSeek-Flash".into();
                registry.model_policy.reasoning_effort =
                    Some(hanafubuki_agent::ModelReasoningEffort::Low);
                Ok(())
            })
            .unwrap();
    };
    let mut harness =
        Harness::start_configured(Vec::new(), true, TranscriptMode::Terminal, configure);
    harness.type_and_submit("This is a compaction integration test. First call exec_command with `echo before_compact_probe`. Then call new_context exactly once. After the context compaction, call exec_command with `echo after_compact_probe`, then reply exactly LIVE_COMPACTION_OK. You must actually call these tools, in this order, and finish the task after the compaction. Keep reasoning and replies short.");
    harness.pump_until("the live compaction", |h| h.compacted_cells() > 0);
    harness.pump_until_screen_shows("LIVE_COMPACTION_OK");
    harness.pump_until_turn_ends();
    assert_eq!(harness.compacted_cells(), 1, "{}", harness.transcript());
    let transcript = harness.transcript();
    assert!(
        transcript.find(COMPACTED).unwrap() < transcript.rfind("after_compact_probe").unwrap(),
        "{transcript}"
    );
    println!("Live compaction transcript:\n{transcript}");
    harness.key(KeyCode::Esc);
    let session = harness.app.bridge.session_id().unwrap();
    let mut restarted = harness.restart();
    restarted.type_and_submit(&format!("/resume {}", session.value()));
    restarted.pump_until("the restarted session", |h| {
        h.app.bridge.session_id() == Some(session)
    });
    restarted.exchange(
        "The compaction test is complete. Reply with the words LIVE, RESTART, OK joined by underscores, without tools.",
        "LIVE_RESTART_OK",
    );
    println!("Live restart transcript:\n{}", restarted.transcript());
    assert!(!restarted.transcript().contains("recovery obligation"));
    assert!(!restarted.transcript().contains("turn was not interrupted"));
}

#[test]
fn mid_turn_compaction_continues_thinking_and_tools_and_restarts() {
    use hanafubuki_agent::test_support::{reasoning_answer_events, reasoning_tool_events};
    use ratatui::crossterm::event::KeyCode;

    let mut harness = Harness::start_configured(
        vec![
            (
                with_input_tokens(super::command_call("echo before-compact"), 90_000),
                Duration::ZERO,
            ),
            (
                assistant_events("The command ran. Continue the task."),
                Duration::ZERO,
            ),
            (
                reasoning_tool_events(
                    "Continue after compaction.",
                    "exec_command",
                    &super::command_arguments("echo after-compact"),
                ),
                Duration::ZERO,
            ),
            (
                reasoning_answer_events("Finished checking.", "Compaction continuation done."),
                Duration::ZERO,
            ),
            (assistant_events("Restart continued."), Duration::ZERO),
        ],
        true,
        TranscriptMode::Terminal,
        |config| {
            config
                .set_user_value("permissionMode", "full_access")
                .unwrap();
            config
                .mutate_providers(1, |registry| {
                    registry.model_policy.context_window_tokens = Some(100_000);
                    Ok(())
                })
                .unwrap();
        },
    );
    let session = harness.exchange("Run the checks.", "Compaction continuation done.");
    assert_eq!(harness.compacted_cells(), 1);
    let folded = harness.pump_until_screen_shows("▸ Worked for");
    assert!(folded.contains("Compaction continuation done."), "{folded}");
    assert!(!folded.contains(COMPACTED), "{folded}");
    assert!(!folded.contains("after-compact"), "{folded}");
    harness.key(KeyCode::Esc);
    assert!(!harness.transcript().contains("turn was not interrupted"));
    let mut restarted = harness.restart();
    restarted.type_and_submit(&format!("/resume {}", session.value()));
    restarted.pump_until("the restarted session", |h| {
        h.app.bridge.session_id() == Some(session)
    });
    restarted.exchange("Continue after restart.", "Restart continued.");
    assert!(!restarted.transcript().contains("recovery obligation"));
}

#[test]
fn failure_immediately_after_mid_turn_compaction_ends_working_and_restarts() {
    use hanafubuki_agent::test_support::http_error;

    let mut harness = Harness::start_configured(
        vec![
            (
                with_input_tokens(super::command_call("echo before-compact"), 90_000),
                Duration::ZERO,
            ),
            (assistant_events("The command ran."), Duration::ZERO),
            (
                http_error(
                    400,
                    r#"{"error":{"message":"post-compaction request refused"}}"#,
                ),
                Duration::ZERO,
            ),
            (assistant_events("Recovered."), Duration::ZERO),
        ],
        true,
        TranscriptMode::Terminal,
        |config| {
            config
                .set_user_value("permissionMode", "full_access")
                .unwrap();
            config
                .mutate_providers(1, |registry| {
                    registry.model_policy.context_window_tokens = Some(100_000);
                    Ok(())
                })
                .unwrap();
        },
    );
    harness.type_and_submit("Run the checks.");
    harness.pump_until("the post-compaction failure", |h| {
        h.transcript().contains("post-compaction request refused")
    });
    harness.pump_until_turn_ends();
    assert_eq!(harness.compacted_cells(), 1);
    let session = harness.app.bridge.session_id().unwrap();
    let mut restarted = harness.restart();
    restarted.type_and_submit(&format!("/resume {}", session.value()));
    restarted.pump_until("the restarted session", |h| {
        h.app.bridge.session_id() == Some(session)
    });
    restarted.exchange("Try again.", "Recovered.");
}

impl Harness {
    /// The `background` strategy over a window of 100,000 tokens. The
    /// first two responses are the exchanges [`Harness::two_long_exchanges`]
    /// has; the second reports 70,000 input tokens, between the background
    /// threshold (65%) and the foreground one (80%), so the session starts a
    /// compaction of the first exchange in the background, whose summary is
    /// the third response.
    fn background(responses: Vec<(Vec<u8>, Duration)>) -> Self {
        let mut all = vec![
            (assistant_events(&FIRST_ANSWER.repeat(100)), Duration::ZERO),
            (
                with_input_tokens(assistant_events("Done."), 70_000),
                Duration::ZERO,
            ),
        ];
        all.extend(responses);
        Self::start_configured(all, true, TranscriptMode::Terminal, |config| {
            config
                .mutate_providers(1, |registry| {
                    registry.model_policy.context_window_tokens = Some(100_000);
                    Ok(())
                })
                .unwrap();
            config
                .write_settings(AgentSettingsPatch {
                    compaction: Some(AgentCompactionSettings {
                        strategy: AgentCompactionStrategy::Background,
                        ..AgentCompactionSettings::default()
                    }),
                    ..AgentSettingsPatch::default()
                })
                .unwrap();
        })
    }

    fn two_long_exchanges(&mut self) {
        self.exchange("Hello.", FIRST_ANSWER.trim_end());
        self.exchange("Go on.", "Done.");
    }

    fn background_compaction(&self) -> Option<AgentBackgroundCompactionState> {
        let agent = self.runtime.slot().agent().unwrap();
        let session_id = self.app.bridge.session_id().unwrap();
        agent.snapshot(session_id).unwrap().background_compaction
    }

    fn check_compaction_disclosure(&mut self, answer: &str) {
        let folded = self.pump_until_screen_shows("▸ Worked for");
        assert!(folded.contains(answer), "{folded}");
        assert!(!folded.contains(COMPACTED), "{folded}");
        self.unfold_tools();
        let expanded = self.pump_until_screen_shows(COMPACTED);
        assert!(expanded.contains("▾ Worked for"), "{expanded}");
        self.click_on("▾ Worked for");
        let folded = self.pump_until_screen_shows("▸ Worked for");
        assert!(!folded.contains(COMPACTED), "{folded}");
    }

    fn compacted_cells(&self) -> usize {
        self.transcript().matches(COMPACTED).count()
    }

    /// Leaves the session and resumes it, which replays its transcript.
    fn resume_again(&mut self, last_answer: &str) {
        let session_id = self.app.bridge.session_id().unwrap();
        self.type_and_submit("/new");
        self.pump_until("no session", |harness| {
            harness.app.bridge.session_id().is_none()
        });
        assert_eq!(self.compacted_cells(), 0);
        self.type_and_submit(&format!("/resume {}", session_id.value()));
        self.pump_until("the resumed transcript", |harness| {
            harness.transcript().contains(last_answer)
        });
    }
}

#[test]
fn a_compaction_taken_from_the_background_shows_once_in_the_turn_that_took_it() {
    let mut harness = Harness::background(vec![
        (assistant_events("The user said hello."), Duration::ZERO),
        (assistant_events("Still here."), Duration::ZERO),
    ]);
    harness.two_long_exchanges();
    harness.pump_until("the background compaction to be ready", |harness| {
        harness.background_compaction() == Some(AgentBackgroundCompactionState::Ready)
    });
    assert_eq!(harness.compacted_cells(), 0);

    harness.exchange("Are you there?", "Still here.");
    let transcript = harness.transcript();
    assert_eq!(harness.compacted_cells(), 1, "{transcript}");
    let question = transcript.find("Are you there?").unwrap();
    let compacted = transcript.find(COMPACTED).unwrap();
    let answer = transcript.find("Still here.").unwrap();
    assert!(question < compacted && compacted < answer, "{transcript}");
    let agent = harness.runtime.slot().agent().unwrap();
    let compaction = agent
        .snapshot(harness.app.bridge.session_id().unwrap())
        .unwrap()
        .compaction
        .unwrap();
    assert_eq!(
        serde_json::to_value(compaction.phase).unwrap(),
        "background"
    );
    assert_eq!(harness.server.requests().len(), 4);
    harness.check_compaction_disclosure("Still here.");

    harness.resume_again("Still here.");
    assert_eq!(harness.compacted_cells(), 1, "{}", harness.transcript());
    harness.check_compaction_disclosure("Still here.");
}

#[test]
fn status_shows_a_compaction_running_in_the_background() {
    // The summary is held, so the compaction is still running when `/status`
    // reads the session; the Agent's shutdown cancels it.
    let mut harness = Harness::background(vec![(
        assistant_events("The user said hello."),
        Duration::from_secs(30),
    )]);
    harness.two_long_exchanges();
    harness.pump_until("the background compaction to run", |harness| {
        harness.background_compaction() == Some(AgentBackgroundCompactionState::Running)
    });
    harness.type_and_submit("/status");
    harness.pump_until_screen_shows("Overview");
    harness.key(KeyCode::Left);
    let screen = harness.pump_until_screen_shows("compacting in the background");
    assert!(screen.contains("Compaction:"), "{screen}");
    assert_eq!(harness.compacted_cells(), 0);
}

#[test]
fn compact_shows_one_cell_and_a_resumed_session_replays_it_once() {
    let mut harness = Harness::start(vec![
        assistant_events("The answer is 42."),
        assistant_events("The user asked for the answer."),
        assistant_events("Still here."),
    ]);
    harness.exchange("What is the answer?", "The answer is 42.");
    harness.type_and_submit("/compact");
    harness.pump_until("the compaction's cell", |harness| {
        harness.compacted_cells() > 0
    });
    harness.pump_until_screen_shows(COMPACTED);
    // Whatever `/compact` still had to say has arrived by the next answer.
    harness.exchange("Are you there?", "Still here.");
    assert_eq!(harness.compacted_cells(), 1, "{}", harness.transcript());

    harness.resume_again("Still here.");
    assert_eq!(harness.compacted_cells(), 1, "{}", harness.transcript());
    harness.pump_until_screen_shows(COMPACTED);
}

/// `/compact` takes no turn, but the session takes none until it ends: what
/// is typed with Tab meanwhile waits for it instead of reaching a session
/// that cannot start a turn yet, and starts one once the compaction is over.
#[test]
fn a_message_typed_during_compact_waits_for_it_to_end() {
    let mut harness = Harness::start(vec![
        assistant_events("The answer is 42."),
        [
            hanafubuki_agent::test_support::HOLD.as_bytes(),
            &assistant_events("The user asked for the answer."),
        ]
        .concat(),
        assistant_events("Still here."),
    ]);
    harness.exchange("What is the answer?", "The answer is 42.");

    harness.type_and_submit("/compact");
    harness.pump_until("the compaction to start", |harness| {
        harness.app.chat_widget.is_compacting()
    });
    harness.type_draft("Are you there?");
    harness.key(KeyCode::Tab);
    // Queued, not sent: the compaction has not ended, so no turn of its own
    // was asked for.
    assert!(harness.app.chat_widget.is_compacting());
    harness.pump_until("the held compaction request", |h| {
        h.server.requests().len() >= 2
    });
    let screen = harness.pump_until_screen_shows("Are you there?");
    assert_eq!(
        harness.server.requests().len(),
        2,
        "the message must not start a turn"
    );
    harness.server.hold.notify_one();
    assert!(screen.contains("Are you there?"), "{screen}");

    harness.pump_until("the queued message's turn", |harness| {
        harness.transcript().contains("Still here.")
    });
    harness.pump_until_turn_ends();
    let transcript = harness.transcript();
    assert_eq!(harness.compacted_cells(), 1, "{transcript}");
    assert!(
        transcript.find(COMPACTED).unwrap() < transcript.find("Still here.").unwrap(),
        "{transcript}"
    );
    assert_eq!(harness.server.requests().len(), 3);
}

#[test]
fn failed_compactions_each_keep_their_entry_and_automatic_failure_is_in_warnings() {
    const WARNING: &str = "Context compaction failed";
    // A summary that calls a tool is refused, so both compactions fail.
    let mut harness = Harness::start_configured(
        vec![
            (
                with_input_tokens(assistant_events("The answer is 42."), 90_000),
                Duration::ZERO,
            ),
            (tool_events("skills_list", "{}"), Duration::ZERO),
            (tool_events("skills_list", "{}"), Duration::ZERO),
        ],
        true,
        TranscriptMode::Terminal,
        |config| {
            config
                .mutate_providers(1, |registry| {
                    registry.model_policy.context_window_tokens = Some(100_000);
                    Ok(())
                })
                .unwrap();
        },
    );
    harness.exchange("What is the answer?", "The answer is 42.");

    harness.type_and_submit("/compact");
    harness.pump_until_screen_shows("the conversation was not compacted");
    assert_eq!(harness.transcript().matches(WARNING).count(), 1);

    // Over the threshold, the next turn compacts first, and fails with it.
    harness.type_and_submit("Are you there?");
    harness.pump_until("the automatic compaction failure", |harness| {
        harness.transcript().matches(WARNING).count() == 2
    });
    harness.pump_until_turn_ends();
    let transcript = harness.transcript();
    assert_eq!(transcript.matches(WARNING).count(), 2, "{transcript}");
    assert!(
        transcript.contains("local compaction returned a forbidden output item"),
        "{transcript}"
    );
    harness.type_and_submit("/warnings");
    let list = harness.pump_until_screen_shows("1 compaction");
    assert!(list.contains(&format!("[compaction] {WARNING}")), "{list}");
}

/// The Provider refuses the second turn's request as too long, in its
/// stream, naming the model's window: the conversation says once that the
/// window is taken, then shows the compaction, and the turn goes on.
#[test]
fn a_window_learned_from_a_refusal_shows_once_before_the_compaction() {
    const LEARNED: &str = "The Provider refused the request as too long; this model's window is taken as 50000 from now on.";
    let refusal = concat!(
        "data: {\"type\":\"response.failed\",\"response\":{\"id\":\"resp-refused\",",
        "\"error\":{\"code\":\"context_length_exceeded\",",
        "\"message\":\"This model's maximum context length is 50000 tokens.\"}}}\n\n"
    );
    let mut harness = Harness::start(vec![
        assistant_events(&FIRST_ANSWER.repeat(100)),
        refusal.as_bytes().to_vec(),
        assistant_events("The user said hello."),
        assistant_events("Still here."),
    ]);
    harness.exchange("Hello.", FIRST_ANSWER.trim_end());

    harness.exchange("Are you there?", "Still here.");

    let transcript = harness.transcript();
    assert_eq!(transcript.matches(LEARNED).count(), 1, "{transcript}");
    let learned = transcript.find(LEARNED).unwrap();
    let compacted = transcript.find(COMPACTED).unwrap();
    let answer = transcript.find("Still here.").unwrap();
    assert!(learned < compacted && compacted < answer, "{transcript}");
    assert_eq!(harness.server.requests().len(), 4);
}
