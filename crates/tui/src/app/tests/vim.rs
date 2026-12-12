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
    h.type_and_submit("start");
    h.pump_until("first request", |h| h.server.requests().len() == 1);
    h.type_and_submit("/vim");
    h.pump_until_screen_shows("INSERT");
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
