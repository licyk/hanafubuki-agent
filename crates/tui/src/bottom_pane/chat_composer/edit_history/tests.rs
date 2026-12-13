// Modified from OpenAI Codex e03a040551 (Apache-2.0).

use super::*;
use crate::app_event::AppEventSender;
use ratatui::crossterm::event::{KeyCode, KeyModifiers};

fn editor() -> ChatComposer {
    ChatComposer::new(
        true,
        AppEventSender::new(std::sync::mpsc::channel().0),
        false,
        String::new(),
    )
}

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn undo(c: &mut ChatComposer) {
    c.handle_key_event(key(KeyCode::F(7)));
}

fn redo(c: &mut ChatComposer) {
    c.handle_key_event(KeyEvent::new(KeyCode::F(7), KeyModifiers::SHIFT));
}

#[test]
fn ctrl_alt_h_deletes_a_word_as_a_separate_undo_step_even_during_a_paste_burst() {
    for disabled in [false, true] {
        let mut c = editor();
        c.set_disable_paste_burst(disabled);
        let now = Instant::now();
        for ch in "hello world".chars() {
            c.handle_key_event_at(key(KeyCode::Char(ch)), now);
        }
        c.handle_key_event_at(
            KeyEvent::new(
                KeyCode::Char('h'),
                KeyModifiers::CONTROL | KeyModifiers::ALT,
            ),
            now,
        );
        assert_eq!(c.textarea.text(), "hello ");
        undo(&mut c);
        assert_eq!(c.textarea.text(), "hello world");
    }
}

#[test]
#[cfg_attr(not(windows), ignore = "AltGr modifier only applies on Windows")]
fn rebinding_delete_word_returns_its_old_key_to_altgr_input() {
    let mut c = editor();
    let (map, warnings) = keymap::Keymap::resolve(
        &[(
            "editor".to_owned(),
            [("delete_backward_word".to_owned(), vec!["ctrl-alt-k".into()])].into(),
        )]
        .into(),
    );
    assert!(warnings.is_empty(), "{warnings:?}");
    keymap::install(map);
    let altgr = |ch| KeyEvent::new(KeyCode::Char(ch), KeyModifiers::CONTROL | KeyModifiers::ALT);
    c.set_text_content("hello ".into());
    c.handle_key_event(altgr('h'));
    c.flush_pending_paste();
    assert_eq!(c.textarea.text(), "hello h");
    c.handle_key_event(altgr('k'));
    assert_eq!(c.textarea.text(), "hello ");
    keymap::install(keymap::Keymap::default());
}

#[test]
fn typing_a_pause_motion_deleting_and_branching() {
    let mut c = editor();
    let start = Instant::now();
    for (i, ch) in "ha好".chars().enumerate() {
        c.handle_key_event_at(
            key(KeyCode::Char(ch)),
            start + Duration::from_millis(90 * i as u64),
        );
    }
    for (i, ch) in "ab".chars().enumerate() {
        c.handle_key_event_at(
            key(KeyCode::Char(ch)),
            start + Duration::from_millis(1000 + 90 * i as u64),
        );
    }
    // Undo before the last pending character has been painted.
    undo(&mut c);
    assert_eq!(c.textarea.text(), "ha好");
    undo(&mut c);
    assert!(c.is_empty());
    redo(&mut c);
    redo(&mut c);
    assert_eq!(c.textarea.text(), "ha好ab");
    for code in [KeyCode::Left, KeyCode::Backspace, KeyCode::Backspace] {
        c.handle_key_event(key(code));
    }
    assert_eq!(c.textarea.text(), "hab");
    undo(&mut c);
    assert_eq!(c.textarea.cursor(), "ha好a".len());
    c.handle_paste("xx".to_owned());
    redo(&mut c);
    assert_eq!(c.textarea.text(), "ha好axxb");
}

#[test]
fn one_undo_per_completion_or_ime_paste() {
    let mut c = editor();
    c.set_text_content("/res".to_owned());
    c.handle_key_event(key(KeyCode::Tab));
    assert_eq!(c.textarea.text(), "/resume ");
    undo(&mut c);
    assert_eq!(c.textarea.text(), "/res");
    undo(&mut c);
    assert!(c.is_empty());
    let start = Instant::now();
    for ch in "中文输入法粘贴".chars() {
        c.handle_key_event_at(key(KeyCode::Char(ch)), start);
    }
    c.flush_pending_paste();
    assert_eq!(c.textarea.text(), "中文输入法粘贴");
    undo(&mut c);
    assert!(c.is_empty());
    assert!(c.edits.undo.is_empty());
    redo(&mut c);
    assert_eq!(c.textarea.text(), "中文输入法粘贴");
}

#[test]
fn only_undo_is_bounded() {
    let mut c = editor();
    for _ in 0..MAX_UNDO_STEPS + 3 {
        c.handle_paste("字".to_owned());
    }
    assert_eq!(c.edits.undo.len(), MAX_UNDO_STEPS);
    for _ in 0..MAX_UNDO_STEPS + 1 {
        undo(&mut c);
    }
    assert_eq!(c.textarea.text(), "字字字");
    let long = "x".repeat(MAX_UNDO_BYTES + 1);
    c.handle_paste(long.clone());
    c.handle_paste("tail".into());
    undo(&mut c);
    assert_eq!(c.current_text_with_pending(), format!("字字字{long}tail"));
    assert!(c.edits.undo.is_empty() && c.edits.redo.is_empty());
}
