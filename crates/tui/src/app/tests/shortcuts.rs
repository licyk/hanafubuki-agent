//! The keys `?` lists, end to end over the standalone Agent, in Scrollback
//! and Fullscreen: Shift+Tab switches the mode, Alt+, and Alt+. step the
//! effort through what `/effort` offers (and are refused during a turn as
//! it is), Alt+Left and Alt+Right step through the session and its
//! subagents on an empty composer.

use std::time::{Duration, Instant};

use hanafubuki_agent::test_support::assistant_events;
use hanafubuki_agent::{AgentProviderModelCatalogRequest, AgentSessionMode};
use ratatui::crossterm::event::{KeyCode, KeyModifiers};

use super::subagents::spawn_and_wait;
use super::Harness;
use crate::transcript_mode::TranscriptMode;

impl Harness {
    fn session_mode(&self) -> AgentSessionMode {
        let agent = self.runtime.slot().agent().unwrap();
        agent
            .snapshot(self.app.bridge.session_id().unwrap())
            .unwrap()
            .mode
    }

    fn session_effort(&self) -> Option<String> {
        let agent = self.runtime.slot().agent().unwrap();
        agent
            .snapshot(self.app.bridge.session_id().unwrap())
            .unwrap()
            .reasoning_effort
            .map(|effort| effort.to_string())
    }

    fn alt(&mut self, code: KeyCode) {
        if self.app.chat_widget.report_open() {
            self.key(KeyCode::Esc);
        }
        self.key_with(code, KeyModifiers::ALT);
    }
}

#[test]
fn shortcut_help_arrows_scroll_independently() {
    let mut h = Harness::owned(vec![]);
    h.tui.terminal.backend_mut().resize(60, 14);
    h.key(KeyCode::Char('?'));
    h.pump_until_screen_shows("Keyboard shortcuts");
    h.click_on("↓ scroll");
    h.pump_until("the title scrolls away", |h| {
        !h.screen().contains("Keyboard shortcuts")
    });
    h.click_on("↑/↓ scroll");
    h.pump_until_screen_shows("Keyboard shortcuts");
}

#[test]
fn shortcut_help_consumes_keys_without_interrupting_an_active_turn() {
    for mode in [TranscriptMode::Terminal, TranscriptMode::Owned] {
        let answer = [
            hanafubuki_agent::test_support::HOLD.as_bytes(),
            &assistant_events("Still running."),
        ]
        .concat();
        let mut harness = Harness::start_with(vec![answer], true, mode);
        harness.type_and_submit("Keep working.");
        harness.pump_until("the model request", |h| {
            h.app.chat_widget.is_task_running() && h.server.requests().len() == 1
        });
        harness.key(KeyCode::Char('?'));
        let shown = harness.pump_until_screen_shows("Keyboard shortcuts");
        assert!(shown.contains("esc close"), "{shown}");
        assert!(shown.contains("tab Keyboard"), "{shown}");
        harness.key(KeyCode::Tab);
        harness.pump_until_screen_shows("Modifiers");
        harness.key(KeyCode::Char('x'));
        harness.key(KeyCode::Enter);
        harness.key_with(KeyCode::Char('t'), KeyModifiers::CONTROL);
        harness.key(KeyCode::Esc);
        harness.pump_until("help dismissed", |h| {
            !h.screen().contains("Keyboard shortcuts")
        });
        assert!(harness.app.chat_widget.composer_text().is_empty());
        assert!(harness.app.overlay.is_none());
        harness.server.hold.notify_one();
        harness.pump_until_screen_shows("Still running.");
        assert_eq!(harness.server.requests().len(), 1);
    }
}

#[test]
fn shift_tab_switches_the_mode_in_both_presentations() {
    for mode in [TranscriptMode::Terminal, TranscriptMode::Owned] {
        let mut harness = Harness::start_with(Vec::new(), true, mode);
        harness.key(KeyCode::Char('?'));
        let shown = harness.pump_until_screen_shows("Keyboard shortcuts");
        assert!(shown.contains("Change mode"), "{shown}");
        assert!(shown.contains("/keymap customize"), "{shown}");
        harness.key(KeyCode::Char('?'));

        harness.key(KeyCode::BackTab);
        harness.pump_until_screen_shows("Mode set to plan");
        assert_eq!(harness.session_mode(), AgentSessionMode::Plan);
        harness.key(KeyCode::Esc);
        harness.key_with(KeyCode::Tab, KeyModifiers::SHIFT);
        harness.pump_until_screen_shows("Mode set to default");
        assert_eq!(harness.session_mode(), AgentSessionMode::Default);
    }
}

/// The listing reports `low` and `high`: an unset effort starts at the
/// first, and the steps stop at either end.
#[test]
fn alt_comma_and_period_step_the_effort_through_the_listed_levels() {
    let listing = serde_json::json!({"data": [
        {"id": "fixture-model", "reasoning": {"supported_efforts": ["high", "low"]}}
    ]});
    let mut harness = Harness::owned(vec![listing.to_string().into_bytes()]);
    let agent = harness.runtime.slot().agent().unwrap();
    let call = agent.clone();
    agent
        .runtime()
        .block_on(async move {
            call.list_provider_models(AgentProviderModelCatalogRequest::default())
                .await
        })
        .unwrap()
        .unwrap();

    harness.alt(KeyCode::Char('.'));
    harness.pump_until_screen_shows("Reasoning effort set to high");
    assert_eq!(harness.session_effort().as_deref(), Some("high"));
    assert!(harness
        .transcript()
        .contains("Reasoning effort set to high"));
    assert!(!harness.app.chat_widget.report_open());
    harness.alt(KeyCode::Char('.'));
    harness.pump_until_screen_shows("Reasoning is already at the highest level (High).");
    assert!(harness
        .transcript()
        .contains("Reasoning is already at the highest level (High)."));
    assert!(!harness.app.chat_widget.report_open());
    harness.alt(KeyCode::Char(','));
    harness.pump_until_screen_shows("Reasoning effort set to low");
    assert_eq!(harness.session_effort().as_deref(), Some("low"));
    assert!(harness.transcript().contains("Reasoning effort set to low"));
    assert!(!harness.app.chat_widget.report_open());
    harness.alt(KeyCode::Char(','));
    harness.pump_until_screen_shows("Reasoning is already at the lowest level (Low).");
    assert_eq!(harness.session_effort().as_deref(), Some("low"));
}

/// Two presses before the first step is set (a key held) take two steps.
#[test]
fn quick_effort_steps_each_take_a_level() {
    let listing = serde_json::json!({"data": [
        {"id": "fixture-model", "reasoning": {"supported_efforts": ["low", "medium", "high"]}}
    ]});
    let mut harness = Harness::start(vec![listing.to_string().into_bytes()]);
    let agent = harness.runtime.slot().agent().unwrap();
    let call = agent.clone();
    agent
        .runtime()
        .block_on(async move {
            call.list_provider_models(AgentProviderModelCatalogRequest::default())
                .await
        })
        .unwrap()
        .unwrap();
    harness.type_and_submit("/effort low");
    harness.pump_until_screen_shows("Reasoning effort set to low");
    assert!(harness.transcript().contains("Reasoning effort set to low"));
    assert!(!harness.app.chat_widget.report_open());

    harness.alt(KeyCode::Char('.'));
    harness.alt(KeyCode::Char('.'));
    harness.pump_until("two steps", |harness| {
        harness.session_effort().as_deref() == Some("high")
    });
    assert!(
        !harness.transcript().contains("was not changed"),
        "{}",
        harness.transcript()
    );
}

#[test]
fn an_effort_step_needs_levels_and_works_during_a_turn() {
    let mut harness = Harness::start_timed(
        vec![(assistant_events("Done."), Duration::from_secs(2))],
        true,
        TranscriptMode::Terminal,
    );
    harness.alt(KeyCode::Char('.'));
    harness.pump_until_screen_shows("No reasoning levels are known for this model");
    assert_eq!(harness.session_effort(), None);

    harness.type_and_submit("Take your time.");
    harness.pump_until("the turn to start", |harness| {
        harness.app.chat_widget.is_task_running()
    });
    harness.alt(KeyCode::Char(','));
    // This model knows no reasoning levels, so the step stays: what the key
    // no longer does is refuse for the turn's sake.
    harness.pump_until_screen_shows("No reasoning levels are known for this model");
    assert_eq!(harness.session_effort(), None);
    harness.pump_until_turn_ends();
    assert_eq!(harness.session_effort(), None);
}

#[test]
fn alt_arrows_step_through_the_session_and_its_subagents() {
    for mode in [TranscriptMode::Terminal, TranscriptMode::Owned] {
        step_through_the_subagents(mode);
    }
}

fn step_through_the_subagents(mode: TranscriptMode) {
    let mut harness = Harness::start_with(
        vec![
            spawn_and_wait("Count the files."),
            assistant_events("Twelve files."),
            assistant_events("There are twelve."),
        ],
        true,
        mode,
    );
    let parent = harness.answered("Delegate the count.", "There are twelve.");
    let [child] = harness.subagents_of(parent)[..] else {
        panic!("one subagent");
    };

    harness.alt(KeyCode::Right);
    harness.pump_until_screen_shows("Subagent counter · from Delegate the count.");
    assert_eq!(harness.app.bridge.session_id(), Some(child));
    if mode == TranscriptMode::Owned {
        let back = harness.app.workspace.layout.as_ref().unwrap().back.unwrap();
        harness.click(back.right() - 1, back.y);
    } else {
        // Past the last subagent: the main session again.
        harness.alt(KeyCode::Right);
    }
    harness.pump_until("the main session shown", |harness| {
        harness.app.bridge.session_id() == Some(parent)
    });
    assert!(!harness.app.workspace.second_focused());
    // And back, round the other way.
    harness.alt(KeyCode::Left);
    harness.pump_until("the subagent shown", |harness| {
        harness.app.bridge.session_id() == Some(child)
    });
    harness.alt(KeyCode::Left);
    harness.pump_until("the main session shown", |harness| {
        harness.app.bridge.session_id() == Some(parent)
    });

    // With text in the composer, Alt+Left moves by word: the key is an
    // agent step only on an empty composer, so the session stays and the
    // draft keeps its character.
    // The key's timestamp is advanced instead of the wall clock, so the
    // paste burst settles as it does after a person types.
    let pause = Instant::now() + Duration::from_secs(1);
    harness.key_at(KeyCode::Char('x'), KeyModifiers::NONE, pause);
    harness.alt(KeyCode::Left);
    harness.app.draw(&mut harness.tui).unwrap();
    assert_eq!(harness.app.chat_widget.composer_text(), "x");
    assert_eq!(harness.app.bridge.session_id(), Some(parent));
}

#[test]
fn alt_right_says_when_the_session_has_no_subagents() {
    let mut harness = Harness::owned(vec![assistant_events("Nothing to delegate.")]);
    harness.alt(KeyCode::Right);
    harness.pump_until_screen_shows("This session has no subagents.");
    harness.answered("Hello.", "Nothing to delegate.");
    harness.alt(KeyCode::Left);
    harness.pump_until("the second notice", |harness| {
        harness
            .transcript()
            .matches("This session has no subagents.")
            .count()
            == 2
    });
}

#[test]
fn footer_key_names_and_descriptions_use_the_current_composer_in_both_presentations() {
    for mode in [TranscriptMode::Terminal, TranscriptMode::Owned] {
        let mut h = Harness::start_with(vec![assistant_events("Sent once.")], true, mode);
        for label in ["← for agents", "for agents"] {
            h.pump_until_screen_shows("← for agents");
            h.click_on(label);
            h.pump_until_screen_shows("No sessions yet.");
            h.key(KeyCode::Esc);
            h.pump_until("the command center to close", |h| {
                !h.screen().contains("Agent command center")
            });
        }
        for label in ["? for shortcuts", "for shortcuts"] {
            h.pump_until_screen_shows("? for shortcuts");
            h.click_on(label);
            h.pump_until_screen_shows("Keyboard shortcuts");
            h.click_on("tab Keyboard");
            h.pump_until_screen_shows("Modifiers");
            h.click_on("Change");
            h.pump_until("modifier layer", |h| {
                !h.screen().contains("Modifiers: None")
            });
            h.click_on("esc close");
            h.pump_until("the shortcut guide to close", |h| {
                !h.screen().contains("Keyboard shortcuts")
            });
        }
        h.pump_until_screen_shows("? for shortcuts");
        h.type_draft("Hello desk");
        h.pump_until_screen_shows("enter send");
        h.click_on("send");
        h.pump_until_screen_shows("Sent once.");
        h.pump_until_turn_ends();
        assert_eq!(h.server.requests().len(), 1);
    }
}
