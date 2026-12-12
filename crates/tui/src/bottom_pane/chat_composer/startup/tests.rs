use super::*;
use ratatui::crossterm::event::KeyModifiers;

fn editor() -> StartupDraft {
    StartupDraft::new(AppEventSender::new(std::sync::mpsc::channel().0))
}

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

#[test]
fn nothing_executes_without_a_binding_a_target_and_plain_input() {
    for (text, bound, allowed) in [
        ("not yet", false, true),
        ("  /quit", true, true),
        ("!echo hi", true, true),
        ("setup", true, false),
    ] {
        let mut draft = editor();
        draft.paste(text.into());
        draft.key(key(KeyCode::Enter), bound);
        let mut ready = editor();
        assert!(draft.install(&mut ready.editor, allowed).is_none());
        assert_eq!(ready.text().0, text);
    }
}

#[test]
fn a_pending_message_keeps_later_edits_separate_and_is_consumed_once() {
    let mut draft = editor();
    let long = "粘贴".repeat(850);
    draft.paste(long.clone());
    draft.key(key(KeyCode::Enter), true);
    draft.paste("next\r\n你好".into());
    draft.key(key(KeyCode::Left), true);
    draft.key(key(KeyCode::Enter), true);
    let mut ready = editor();
    assert_eq!(draft.install(&mut ready.editor, true).unwrap().text, long);
    ready.key(key(KeyCode::Char('一')), true);
    assert_eq!(ready.text().0, "next\n你一好");
    assert!(!ready.waiting());
}

#[test]
fn escape_restores_placeholders_and_keeps_any_later_draft() {
    let mut draft = editor();
    let long = "a".repeat(2300);
    draft.paste(long.clone());
    draft.key(key(KeyCode::Enter), true);
    draft.key(key(KeyCode::Esc), true);
    assert_eq!(draft.editor.pending_pastes.len(), 1);
    draft.key(key(KeyCode::Enter), true);
    draft.paste("next".into());
    draft.key(key(KeyCode::Esc), true);
    assert!(!draft.waiting());
    assert_eq!(
        draft.editor.current_text_with_pending(),
        format!("{long}\nnext")
    );
}
