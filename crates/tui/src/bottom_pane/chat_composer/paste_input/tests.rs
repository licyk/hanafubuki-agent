// Modified from OpenAI Codex e03a040551 (Apache-2.0).

use super::super::{PasteBurst, LARGE_PASTE_CHAR_THRESHOLD};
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
fn a_split_cd_path_runs_on_the_first_enter_without_an_image_probe() {
    let text = "/cd /tmp/project/worktree";
    let now = Instant::now();
    for split in 0..=text.len() {
        let mut composer = ChatComposer::new(true, sender(), false, String::new());
        for (time, chunk) in [
            (now, &text[..split]),
            (now + Duration::from_secs(1), &text[split..]),
        ] {
            for ch in chunk.chars() {
                composer.handle_key_event_at(key(KeyCode::Char(ch)), time);
            }
        }
        let (result, _) =
            composer.handle_key_event_at(key(KeyCode::Enter), now + Duration::from_secs(2));
        assert!(
            matches!(result, InputResult::Command(ref command, ref args)
                if command.name == "cd" && args.text == "/tmp/project/worktree"),
            "split at {split}, result {result:?}, pending paste = {}",
            composer.paste_pending(),
        );
    }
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

#[test]
fn pending_first_ascii_char_flushes_as_typed() {
    use ratatui::crossterm::event::KeyCode;
    use ratatui::crossterm::event::KeyEvent;
    use ratatui::crossterm::event::KeyModifiers;

    let mut composer = ChatComposer::new(
        true,
        sender(),
        false,
        "Ask Codex to do anything".to_string(),
    );

    let _ = composer.handle_key_event(KeyEvent::new(KeyCode::Char('h'), KeyModifiers::NONE));
    assert!(composer.is_in_paste_burst());
    assert!(composer.textarea.text().is_empty());

    let flushed =
        composer.handle_paste_burst_flush(Instant::now() + PasteBurst::recommended_flush_delay());
    assert!(flushed, "expected pending first char to flush");
    assert_eq!(composer.textarea.text(), "h");
    assert!(!composer.is_in_paste_burst());
}

#[test]
fn two_fast_ascii_chars_enter_buffer_from_pending_and_flush_as_paste() {
    let mut composer = ChatComposer::new(
        true,
        sender(),
        false,
        "Ask Codex to do anything".to_string(),
    );
    let now = Instant::now();
    let (_, first) = composer.handle_key_event_at(key(KeyCode::Char('a')), now);
    assert!(first.repaint, "the first char repaints to show its preview");
    assert!(first.deadline, "a held first char needs a flush deadline");
    assert!(composer.is_in_paste_burst());
    assert!(composer.typing_preview().is_some());

    let (_, second) = composer.handle_key_event_at(key(KeyCode::Char('b')), now);
    assert!(
        !second.repaint,
        "buffering keeps the visible frame steady until flush"
    );
    assert!(second.deadline, "an active burst keeps its flush deadline");
    assert!(composer.is_in_paste_burst());
    assert!(composer.typing_preview().is_none());
    assert!(composer.textarea.text().is_empty());

    assert!(composer.handle_paste_burst_flush(
        now + PasteBurst::recommended_active_flush_delay() + Duration::from_millis(1)
    ));
    assert_eq!(composer.textarea.text(), "ab");
    assert!(!composer.is_in_paste_burst());
}

#[test]
fn pending_first_char_flushes_before_non_char_esc_paste_and_ime() {
    let mut composer = ChatComposer::new(true, sender(), false, "Placeholder".into());
    let now = Instant::now();
    composer.handle_key_event_at(key(KeyCode::Char('a')), now);
    composer.handle_key_event_at(key(KeyCode::Esc), now + Duration::from_secs(1));
    assert_eq!(composer.textarea.text(), "a");
    assert!(!composer.is_in_paste_burst());

    composer.handle_key_event_at(key(KeyCode::Char('b')), now + Duration::from_secs(2));
    composer.handle_key_event_at(key(KeyCode::Left), now + Duration::from_secs(3));
    assert_eq!(composer.textarea.text(), "ab");
    assert!(!composer.is_in_paste_burst());
    composer.handle_key_event_at(key(KeyCode::End), now + Duration::from_secs(3));

    composer.handle_key_event_at(key(KeyCode::Char('c')), now + Duration::from_secs(4));
    assert!(composer.handle_paste("!".into()));
    assert_eq!(
        composer.textarea.text(),
        "abc!",
        "a pending first char stays ahead of the explicit paste"
    );
    assert!(!composer.is_in_paste_burst());

    composer.handle_key_event_at(key(KeyCode::Char('d')), now + Duration::from_secs(5));
    composer.handle_key_event_at(key(KeyCode::Char('中')), now + Duration::from_secs(6));
    assert_eq!(composer.textarea.text(), "abc!d中");
    assert!(!composer.is_in_paste_burst());
}

#[test]
fn pending_first_char_flushes_when_vim_is_enabled() {
    let mut composer = ChatComposer::new(true, sender(), false, "Placeholder".into());
    let now = Instant::now();
    composer.handle_key_event_at(key(KeyCode::Char('a')), now);
    assert!(composer.is_in_paste_burst());
    composer.set_vim_enabled(true);
    assert_eq!(composer.textarea.text(), "a");
    assert!(!composer.is_in_paste_burst());
}

/// Behavior: fast "paste-like" ASCII input should buffer and then flush as a single paste. If
/// the payload is small, it should insert directly (no placeholder).

#[test]
fn burst_paste_fast_small_buffers_and_flushes_on_stop() {
    use ratatui::crossterm::event::KeyCode;
    use ratatui::crossterm::event::KeyEvent;
    use ratatui::crossterm::event::KeyModifiers;

    let mut composer = ChatComposer::new(
        true,
        sender(),
        false,
        "Ask Codex to do anything".to_string(),
    );

    let count = 32;
    let mut now = Instant::now();
    let step = Duration::from_millis(1);
    for _ in 0..count {
        let _ = composer
            .handle_key_event_at(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE), now);
        assert!(
            composer.is_in_paste_burst(),
            "expected active paste burst during fast typing"
        );
        assert!(
            composer.textarea.text().is_empty(),
            "text should not appear during burst"
        );
        now += step;
    }

    assert!(
        composer.textarea.text().is_empty(),
        "text should remain empty until flush"
    );
    let flush_time = now + PasteBurst::recommended_active_flush_delay() + step;
    let flushed = composer.handle_paste_burst_flush(flush_time);
    assert!(flushed, "expected buffered text to flush after stop");
    assert_eq!(composer.textarea.text(), "a".repeat(count));
    assert!(
        composer.pending_pastes.is_empty(),
        "no placeholder for small burst"
    );
}

/// Behavior: fast "paste-like" ASCII input should buffer and then flush as a single paste. If
/// the payload is large, it should insert a placeholder and defer the full text until submit.

#[test]
fn burst_paste_fast_large_inserts_placeholder_on_flush() {
    let mut composer = ChatComposer::new(
        true,
        sender(),
        false,
        "Ask Codex to do anything".to_string(),
    );

    let count = LARGE_PASTE_CHAR_THRESHOLD + 1; // > threshold to trigger placeholder
    let mut now = Instant::now();
    let step = Duration::from_millis(1);
    for _ in 0..count {
        let _ = composer
            .handle_key_event_at(KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE), now);
        now += step;
    }

    // Nothing should appear until we stop and flush
    assert!(composer.textarea.text().is_empty());
    let flush_time = now + PasteBurst::recommended_active_flush_delay() + step;
    let flushed = composer.handle_paste_burst_flush(flush_time);
    assert!(flushed, "expected flush after stopping fast input");

    let expected_placeholder = format!("[Pasted Content {count} chars]");
    assert_eq!(composer.textarea.text(), expected_placeholder);
    assert_eq!(composer.pending_pastes.len(), 1);
    assert_eq!(composer.pending_pastes[0].0, expected_placeholder);
    assert_eq!(composer.pending_pastes[0].1.len(), count);
    assert!(composer.pending_pastes[0].1.chars().all(|c| c == 'x'));
}
