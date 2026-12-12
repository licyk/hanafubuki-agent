// Modified from OpenAI Codex e03a040551 (Apache-2.0).

use super::super::{InputKind, InputResult};
use super::*;
use crate::app_event::AppEventSender;
use crate::render::renderable::Renderable;
use ratatui::{buffer::Buffer, layout::Rect};

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}
fn press(c: &mut ChatComposer, s: &str) {
    for ch in s.chars() {
        let code = match ch {
            '\n' => KeyCode::Enter,
            '\x1b' => KeyCode::Esc,
            '\x08' => KeyCode::Backspace,
            _ => KeyCode::Char(ch),
        };
        assert!(
            matches!(c.handle_key_event(key(code)).0, InputResult::None),
            "{s:?} submitted on {ch:?}"
        );
    }
}
fn normal(s: &str) -> ChatComposer {
    let mut c = ChatComposer::new(
        true,
        AppEventSender::new(std::sync::mpsc::channel().0),
        false,
        "Prompt".into(),
    );
    c.set_text_content(s.into());
    c.set_vim_enabled(true);
    assert_eq!(c.vim.label(), Some("INSERT"));
    press(&mut c, "\x1b0");
    assert!(c.vim.normal());
    c
}

#[test]
fn counted_changes_search_registers_and_dot_use_semantic_commands() {
    let mut c = normal("one two three four five six seven eight nine");
    press(&mut c, "2d2w");
    assert_eq!(c.textarea.text(), "five six seven eight nine");
    press(&mut c, ".");
    assert_eq!(c.textarea.text(), "nine");
    press(&mut c, "u");
    assert_eq!(c.textarea.text(), "five six seven eight nine");
    press(&mut c, "cwnew\x1b");
    assert_eq!(c.textarea.text(), "new six seven eight nine");
    press(&mut c, "w.");
    assert_eq!(c.textarea.text(), "new new seven eight nine");
    press(&mut c, "u");
    assert_eq!(c.textarea.text(), "new six seven eight nine");
    press(&mut c, "0d/seven\n");
    assert_eq!(c.textarea.text(), "seven eight nine");
    press(&mut c, "P");
    assert_eq!(c.textarea.text(), "new six seven eight nine");
}

#[test]
fn text_objects_find_and_pending_keys_do_not_submit() {
    let mut c = normal("hi (a[b]) ok");
    press(&mut c, "faci(test\x1b");
    assert_eq!(c.textarea.text(), "hi (test) ok");
    press(&mut c, "da(");
    assert_eq!(c.textarea.text(), "hi  ok");
    press(&mut c, "0dfi");
    assert_eq!(c.textarea.text(), "  ok");
    press(&mut c, "dyc\x1bd\ndix");
    assert_eq!(c.textarea.text(), "  ok");
    press(&mut c, "0ccabc\x1b");
    assert_eq!(c.textarea.text(), "abc");
    press(&mut c, "u");
    assert_eq!(c.textarea.text(), "  ok");
}

#[test]
fn replacement_restores_graphemes_and_uses_one_undo_group() {
    let mut c = normal("a👩‍💻中d");
    press(&mut c, "lRXY\x08");
    assert_eq!(c.textarea.text(), "aX中d");
    c.handle_paste("好!".into());
    press(&mut c, "\x1b");
    assert_eq!(c.textarea.text(), "aX好!");
    press(&mut c, "u");
    assert_eq!(c.textarea.text(), "a👩‍💻中d");
    press(&mut c, "0R!");
    assert_eq!(c.input_kind(), InputKind::Shell);
    press(&mut c, "\x08\x1b");
    assert_eq!(c.input_kind(), InputKind::Message);
    assert_eq!(c.textarea.text(), "a👩‍💻中d");
}

#[test]
fn search_wraps_composes_with_operators_and_cancels_independently() {
    let mut c = normal("é你好 test é你好");
    press(&mut c, "/你好");
    let area = Rect::new(0, 0, 36, 7);
    let mut b = Buffer::empty(area);
    c.render(area, &mut b);
    assert!(b.content.iter().any(|s| s.symbol() == "/"));
    assert!(c.cursor_pos(area).is_some());
    press(&mut c, "\nn");
    assert_eq!(c.textarea.cursor(), "é你好 test é".len());
    press(&mut c, "N");
    assert_eq!(c.textarea.cursor(), "é".len());
    press(&mut c, "d/\x08");
    assert!(c.vim.pending.is_none() && c.vim.search.input.is_none());
    press(&mut c, "?é\n");
    assert_eq!(c.textarea.cursor(), 0);
    press(&mut c, "c/test\nstart \x1b");
    assert_eq!(c.textarea.text(), "start test é你好");
}

#[test]
fn fresh_drafts_enter_insert_and_keep_history_search_separate_from_redo() {
    let mut c = normal("");
    press(&mut c, "!printf foo");
    assert_eq!(c.input_kind(), InputKind::Shell);
    assert!(!c.vim.normal());
    assert!(
        matches!(c.handle_key_event(key(KeyCode::Enter)).0, InputResult::Submitted(m) if m.kind==InputKind::Shell && m.command_body()=="printf foo")
    );
    assert!(!c.vim.normal());
    press(&mut c, "draft");
    c.handle_key_event(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL));
    assert!(c.history_search_active());
    press(&mut c, "\x1b");
    assert_eq!(c.textarea.text(), "draft");
    assert_eq!(c.vim.label(), Some("INSERT"));
    let mut c = normal("");
    press(&mut c, "/status");
    assert_eq!(c.input_kind(), InputKind::Command);
    assert!(c.popup_active());
    press(&mut c, "\x1b");
    assert!(c.vim.normal());
    assert!(!c.popup_active());
}

#[test]
fn insert_actions_replay_after_the_bindings_change() {
    let mut c = normal("one two three");
    let (map, warnings) = keymap::Keymap::resolve(
        &[(
            "vim_operator".to_owned(),
            [("motion_word_forward".to_owned(), vec!["z".into()])].into(),
        )]
        .into(),
    );
    assert!(warnings.is_empty(), "{warnings:?}");
    keymap::install(map);
    press(&mut c, "dz");
    keymap::install(keymap::Keymap::default());
    press(&mut c, ".");
    assert_eq!(c.textarea.text(), "three");
}

#[test]
fn linewise_put_respects_empty_drafts_and_final_lines() {
    let mut c = normal("only");
    press(&mut c, "ddp");
    assert_eq!(c.textarea.text(), "only");
    press(&mut c, "yy2p");
    assert_eq!(c.textarea.text(), "only\nonly\nonly");
    press(&mut c, "u");
    assert_eq!(c.textarea.text(), "only");
    let mut c = normal("one\ntwo\n");
    press(&mut c, "3ddp");
    assert_eq!(c.textarea.text(), "one\ntwo\n");
}

#[test]
fn replacement_backspace_cannot_restore_text_from_an_earlier_draft() {
    let mut c = normal("abcd");
    press(&mut c, "Rxy");
    c.apply_external_edit("uv".into());
    press(&mut c, "\x08");
    assert_eq!(c.textarea.text(), "u");
    let mut c = normal("abc");
    press(&mut c, "R!");
    c.set_text_content("!".into());
    press(&mut c, "\x08");
    assert_eq!(c.textarea.text(), "");
    assert_eq!(c.input_kind(), InputKind::Message);
}

#[test]
fn normal_history_uses_the_last_grapheme_and_both_shell_boundaries() {
    use crate::user_message::UserMessage;
    let mut c = normal("");
    c.history
        .record_local_submission(UserMessage::from_text("older"));
    c.history.record_local_submission(UserMessage::shell("a界"));
    press(&mut c, "k");
    assert_eq!(c.input_kind(), InputKind::Shell);
    assert_eq!(c.textarea.cursor(), 1);
    press(&mut c, "k");
    assert_eq!(c.textarea.text(), "older");
    press(&mut c, "j0k");
    assert_eq!(c.textarea.text(), "older");
    press(&mut c, "jx");
    assert_eq!(c.textarea.text(), "a");
}
