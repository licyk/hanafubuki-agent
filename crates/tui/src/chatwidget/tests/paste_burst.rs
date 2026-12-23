use super::*;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::time::{Duration, Instant};

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn composer_row(chat: &ChatWidget) -> String {
    screen(chat, 60)
        .lines()
        .find(|line| line.contains('›'))
        .unwrap_or_default()
        .to_string()
}

fn frame_requests(events: &Receiver<AppEvent>) -> Vec<Instant> {
    events
        .try_iter()
        .filter_map(|event| match event {
            AppEvent::ScheduleFrame(at) => Some(at),
            _ => None,
        })
        .collect()
}

#[test]
fn single_ascii_first_char_is_previewed_and_asks_for_one_frame() {
    let (mut chat, events) = chat();
    drain(&events);
    let at = Instant::now();
    chat.handle_key_event_at(key(KeyCode::Char('z')), at);

    assert!(chat.buffering_paste());
    assert_eq!(chat.composer_text(), "");
    assert!(composer_row(&chat).contains('z'));
    let requests = frame_requests(&events);
    assert_eq!(requests.len(), 1, "one coalesced immediate frame request");
    assert!(
        requests[0] <= Instant::now(),
        "the preview frame is requested immediately"
    );
}

#[test]
fn fast_ascii_typing_coalesces_frame_requests() {
    let (mut chat, events) = chat();
    drain(&events);
    let at = Instant::now();
    for _ in 0..8 {
        chat.handle_key_event_at(key(KeyCode::Char('z')), at);
    }
    assert!(chat.buffering_paste());
    assert_eq!(chat.composer_text(), "");
    let requests = frame_requests(&events);
    assert!(
        requests.len() <= 1,
        "fast input keeps one pending frame, got {}",
        requests.len()
    );
}

#[test]
fn stale_paste_burst_flushes_on_deadline_and_draws_typed_text() {
    let (mut chat, events) = chat();
    drain(&events);
    let at = Instant::now();
    chat.handle_key_event_at(key(KeyCode::Char('7')), at);
    assert!(chat.buffering_paste());
    let flushed = chat.on_paste_burst_deadline(at + Duration::from_secs(1));
    assert!(flushed);
    assert_eq!(chat.composer_text(), "7");
    assert!(screen(&chat, 60).contains('7'));
}
