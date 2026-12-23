// Modified from OpenAI Codex e03a040551 (Apache-2.0).

use super::Harness;
use ratatui::crossterm::event::{KeyCode, KeyModifiers};

#[test]
fn vim_toggles_locally_and_insert_escape_does_not_interrupt_work() {
    use hanafubuki_agent::test_support::assistant_events;
    use std::time::Duration;
    let mut h = Harness::start_timed(
        vec![(assistant_events("Waiting"), Duration::from_secs(30))],
        true,
        crate::transcript_mode::TranscriptMode::Terminal,
    );
    h.type_and_submit("/vim");
    h.pump_until_screen_shows("INSERT");
    h.type_and_submit("start");
    h.pump_until("first request", |h| h.server.requests().len() == 1);
    for c in "one two".chars() {
        h.key(KeyCode::Char(c));
    }
    h.key(KeyCode::Esc);
    h.pump_until_screen_shows("NORMAL");
    assert!(h.app.chat_widget.is_task_running());
    for c in "0dw".chars() {
        h.key(KeyCode::Char(c));
    }
    assert_eq!(h.app.chat_widget.composer_text(), "two");
    h.key(KeyCode::Char('u'));
    assert_eq!(h.app.chat_widget.composer_text(), "one two");
    h.key_with(KeyCode::Char('r'), KeyModifiers::CONTROL);
    assert_eq!(h.app.chat_widget.composer_text(), "two");
    h.key(KeyCode::Char('d'));
    h.key(KeyCode::Enter);
    assert_eq!(h.app.chat_widget.composer_text(), "two");
    assert!(h.app.chat_widget.is_task_running());
    h.key(KeyCode::Esc);
}

#[test]
fn changing_vim_defaults_preserves_drafts_and_unrelated_refreshes_keep_local_toggles() {
    let mut h = Harness::start(Vec::new());
    let mut preferences = h.app.chat_widget.preferences().clone();
    assert!(!h.app.chat_widget.vim_enabled());
    h.app.chat_widget.set_composer_text("draft".to_owned());
    preferences.vim_mode_default = true;
    h.app.apply_preferences(preferences.clone());
    h.key(KeyCode::Esc);
    h.key(KeyCode::Char('0'));
    h.key(KeyCode::Char('x'));
    assert_eq!(h.app.chat_widget.composer_text(), "raft");
    preferences.vim_mode_default = false;
    h.app.apply_preferences(preferences.clone());
    assert!(!h.app.chat_widget.vim_enabled());
    assert_eq!(h.app.chat_widget.composer_text(), "raft");
    preferences
        .keymap
        .entry("global".into())
        .or_default()
        .insert("toggle_vim_mode".into(), vec!["ctrl-q".into()]);
    h.app.apply_preferences(preferences.clone());
    h.key_with(KeyCode::Char('q'), KeyModifiers::CONTROL);
    h.pump_until("the local toggle", |h| h.app.chat_widget.vim_enabled());
    preferences.composer_stars = !preferences.composer_stars;
    h.app.apply_preferences(preferences);
    assert!(h.app.chat_widget.vim_enabled());
    assert_eq!(h.app.chat_widget.composer_text(), "raft");
    assert!(h.server.requests().is_empty());
}

#[test]
fn vim_uses_a_bar_only_in_the_active_insert_editor() {
    for start in [Harness::start, Harness::owned] {
        let mut h = start(Vec::new());
        let mut draw = |code: Option<KeyCode>, enable: bool| {
            if enable {
                h.app.chat_widget.set_vim_enabled(true);
            }
            if let Some(code) = code {
                h.key(code);
            }
            h.app.draw(&mut h.tui).unwrap();
            h.tui.terminal.backend_mut().take_written()
        };
        assert!(!draw(None, false).contains("\x1b[6 q"));
        assert!(draw(None, true).contains("\x1b[6 q"));
        assert!(!draw(None, false).contains("\x1b[6 q"));
        assert!(draw(Some(KeyCode::Esc), false).contains("\x1b[0 q"));
        assert!(!draw(Some(KeyCode::Char('R')), false).contains("\x1b[6 q"));
    }
}

#[test]
fn vim_toggling_says_whether_editing_is_enabled() {
    let mut h = Harness::start(Vec::new());
    h.type_and_submit("/vim");
    assert!(h
        .pump_until_screen_shows("Vim editing enabled")
        .contains("Vim editing enabled"));
    h.type_and_submit("/vim");
    assert!(h
        .pump_until_screen_shows("Vim editing disabled")
        .contains("Vim editing disabled"));
}
