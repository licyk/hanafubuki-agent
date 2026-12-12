// Modified from OpenAI Codex e03a040551 (Apache-2.0).

use super::*;
use crate::app_event::AppEventSender;
use ratatui::crossterm::event::KeyModifiers;
use std::time::Duration;

fn sender() -> AppEventSender {
    AppEventSender::new(std::sync::mpsc::channel().0)
}
fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

#[test]
fn a_pending_prefix_survives_a_bracketed_paste() {
    let mut c = ChatComposer::new(true, sender(), false, String::new());
    c.handle_key_event_at(
        KeyEvent::new(KeyCode::Char('!'), KeyModifiers::NONE),
        Instant::now(),
    );
    c.handle_paste("echo ok".into());
    assert_eq!(c.input_kind(), InputKind::Shell);
    assert_eq!(c.current_text_with_pending(), "!echo ok");
}

#[test]
fn quote_pastes_follow_the_prompt_and_leave_an_unquoted_line() {
    let mut c = ChatComposer::new(true, sender(), false, String::new());
    for (before, after) in [
        ("> source ", "> source 上\n> 下\n\n"),
        ("!echo > ", "!echo > 上\n下\n"),
        ("!> ", "!> 上\n下\n"),
    ] {
        c.set_text_content(before.to_string());
        c.handle_paste("上\r\n下\r\n".into());
        assert_eq!(c.current_text_with_pending(), after);
    }
}

#[test]
fn a_paste_newline_after_one_letter_keeps_the_letter_first() {
    let mut c = ChatComposer::new(true, sender(), false, String::new());
    let now = Instant::now();
    c.handle_key_event_at(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE), now);
    c.handle_key_event_at(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE), now);
    c.handle_paste_burst_flush(now + std::time::Duration::from_secs(1));
    assert_eq!(c.current_text_with_pending(), "a\n");
}

#[test]
fn tab_is_part_of_a_fast_paste_even_in_a_slash_popup() {
    let mut c = ChatComposer::new(true, sender(), false, String::new());
    c.set_text_content("/st".into());
    let now = Instant::now();
    for code in [
        KeyCode::Char('a'),
        KeyCode::Tab,
        KeyCode::Char('2'),
        KeyCode::Enter,
        KeyCode::Tab,
        KeyCode::Char('字'),
    ] {
        let (input, _) = c.handle_key_event_at(key(code), now);
        assert!(matches!(input, InputResult::None));
    }
    c.handle_paste_burst_flush(now + Duration::from_secs(1));
    assert_eq!(c.current_text_with_pending(), "/sta\t2\n\t字");
}

#[test]
fn a_slow_first_frame_does_not_change_the_enter_decision() {
    let now = Instant::now();
    for draw in [false, true] {
        let mut c = ChatComposer::new(true, sender(), false, String::new());
        for ch in "!echo".chars() {
            c.handle_key_event_at(key(KeyCode::Char(ch)), now);
        }
        if draw {
            assert!(c.handle_paste_burst_flush(now + Duration::from_millis(68)));
        }
        assert!(matches!(
            c.handle_key_event_at(key(KeyCode::Enter), now + Duration::from_millis(80))
                .0,
            InputResult::None
        ));
        let (input, _) = c.handle_key_event_at(key(KeyCode::Enter), now + Duration::from_secs(1));
        assert!(
            matches!(input, InputResult::Submitted(m) if m.kind==InputKind::Shell && m.command_body()=="echo")
        );
    }
}

#[test]
fn disabling_detection_flushes_the_prefix_and_explicit_paste_still_folds() {
    let now = Instant::now();
    let mut c = ChatComposer::new(true, sender(), false, String::new());
    c.handle_key_event_at(key(KeyCode::Char('!')), now);
    c.set_disable_paste_burst(true);
    c.handle_key_event_at(key(KeyCode::Char('中')), now);
    c.handle_paste("a".repeat(1001));
    assert_eq!(c.pending_pastes.len(), 1);
    let (input, _) = c.handle_key_event_at(key(KeyCode::Enter), now);
    assert!(
        matches!(input,InputResult::Submitted(m) if m.kind==InputKind::Shell && m.command_body().starts_with("中aa"))
    );
    c.set_disable_paste_burst(false);
    c.handle_key_event_at(key(KeyCode::Char('中')), now);
    assert!(
        matches!(c.handle_key_event_at(key(KeyCode::Enter),now).0,InputResult::Submitted(m) if m.text=="中")
    );
}

#[test]
fn a_typing_preview_does_not_commit_the_pending_character() {
    use crate::render::renderable::Renderable;
    use ratatui::{buffer::Buffer, layout::Rect};
    let mut c = ChatComposer::new(true, sender(), false, "Placeholder".into());
    let now = Instant::now();
    c.handle_key_event_at(key(KeyCode::Char('z')), now);
    let area = Rect::new(0, 0, 40, 5);
    let mut buf = Buffer::empty(area);
    c.render(area, &mut buf);
    assert!(buf.content.iter().any(|cell| cell.symbol() == "z"));
    assert!(c.textarea.is_empty());
    c.handle_key_event_at(key(KeyCode::Char('x')), now);
    c.handle_paste_burst_flush(now + Duration::from_secs(1));
    assert_eq!(c.current_text_with_pending(), "zx");
}

#[test]
fn f7_and_shift_f7_keep_an_atomic_paste_and_shell_intent() {
    let mut c = ChatComposer::new(true, sender(), false, String::new());
    c.handle_paste("!echo ".into());
    c.handle_paste("字".repeat(1300));
    c.handle_key_event(key(KeyCode::F(7)));
    assert_eq!(c.current_text_with_pending(), "!echo ");
    assert_eq!(c.input_kind(), InputKind::Shell);
    assert!(c.pending_pastes.is_empty());
    c.handle_key_event(KeyEvent::new(KeyCode::F(7), KeyModifiers::SHIFT));
    assert_eq!(c.pending_pastes.len(), 1);
    assert_eq!(
        c.current_text_with_pending(),
        format!("!echo {}", "字".repeat(1300))
    );
    assert!(matches!(
        c.handle_key_event(key(KeyCode::Enter)).0,
        InputResult::Submitted(_)
    ));
    c.handle_key_event(key(KeyCode::F(7)));
    assert!(c.is_empty());
}
