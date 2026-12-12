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
        draft.key(key(KeyCode::Enter), bound, Instant::now());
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
    draft.key(key(KeyCode::Enter), true, Instant::now());
    draft.paste("next\r\n你好".into());
    draft.key(key(KeyCode::Left), true, Instant::now());
    draft.key(key(KeyCode::Enter), true, Instant::now());
    let mut ready = editor();
    assert_eq!(draft.install(&mut ready.editor, true).unwrap().text, long);
    ready.key(key(KeyCode::Char('一')), true, Instant::now());
    assert_eq!(ready.text().0, "next\n你一好");
    assert!(!ready.waiting());
}

#[test]
fn escape_restores_placeholders_and_keeps_any_later_draft() {
    let mut draft = editor();
    let long = "a".repeat(2300);
    draft.paste(long.clone());
    draft.key(key(KeyCode::Enter), true, Instant::now());
    draft.key(key(KeyCode::Esc), true, Instant::now());
    assert_eq!(draft.editor.pending_pastes.len(), 1);
    draft.key(key(KeyCode::Enter), true, Instant::now());
    draft.paste("next".into());
    draft.key(key(KeyCode::Esc), true, Instant::now());
    assert!(!draft.waiting());
    assert_eq!(
        draft.editor.current_text_with_pending(),
        format!("{long}\nnext")
    );
}

#[test]
fn provider_setup_keeps_the_launch_prompt_and_the_separate_unsubmitted_draft() {
    let mut target = editor();
    target.paste("from the CLI".into());
    let mut draft = editor();
    let text = "early paste".repeat(180);
    draft.paste(text.clone());
    assert!(draft.install(&mut target.editor, false).is_none());
    assert_eq!(target.text().0, "from the CLI");
    assert_eq!(target.editor.history.navigate_up().unwrap().text, text);
}

#[test]
fn a_plain_paste_cannot_submit_a_prefix_during_or_across_startup() {
    let now = Instant::now();
    let mut draft = editor();
    for ch in "pasted".chars() {
        draft.key(key(KeyCode::Char(ch)), true, now);
    }
    draft.key(key(KeyCode::Enter), true, now);
    assert!(!draft.waiting());
    let mut target = editor();
    assert!(draft.install(&mut target.editor, true).is_none());
    assert_eq!(target.text().0, "pasted\n");
    target.key(key(KeyCode::Enter), true, now);
    assert!(!target.waiting());
    target.paste("end".into());
    target.key(key(KeyCode::Enter), true, now);
    assert!(target.waiting());
}

#[test]
fn undo_during_and_after_startup_never_brings_back_a_sent_message() {
    let mut draft = editor();
    draft.paste("sent".into());
    draft.key(key(KeyCode::Enter), true, Instant::now());
    draft.paste("next".into());
    draft.key(key(KeyCode::F(7)), true, Instant::now());
    assert!(draft.text().0.is_empty());
    draft.paste("again".into());
    let mut ready = editor();
    assert_eq!(draft.install(&mut ready.editor, true).unwrap().text, "sent");
    ready.key(key(KeyCode::F(7)), true, Instant::now());
    ready.key(key(KeyCode::F(7)), true, Instant::now());
    assert!(ready.text().0.is_empty());
}

#[test]
fn a_confirmed_startup_command_binds_only_the_visible_draft() {
    let mut draft = editor();
    draft.paste("/plan !literal".into());
    draft.key(key(KeyCode::Enter), true, Instant::now());
    assert!(draft.waiting());
    draft.paste("later".into());
    let mut ready = editor();
    let queued = draft.install(&mut ready.editor, true).unwrap();
    assert_eq!(queued.kind, crate::user_message::InputKind::Command);
    assert_eq!(queued.command.unwrap().name, "plan");
    assert_eq!(queued.text, "/plan !literal");
    assert_eq!(ready.text().0, "later");
}

#[test]
fn startup_bang_requires_a_second_confirmation_and_hidden_bang_never_executes() {
    for pasted in [true, false] {
        let mut draft = editor();
        let at = Instant::now();
        if pasted {
            draft.paste("!date".into());
        } else {
            for ch in "!date".chars() {
                draft.key(key(KeyCode::Char(ch)), true, at);
            }
        }
        assert_eq!(draft.text().0, "!date");
        draft.key(
            key(KeyCode::Enter),
            true,
            at + std::time::Duration::from_secs(1),
        );
        assert!(!draft.waiting());
        let mut ready = editor();
        assert!(draft.install(&mut ready.editor, true).is_none());
        assert_eq!(
            ready.editor.input_kind(),
            crate::user_message::InputKind::Shell
        );
        assert_eq!(ready.editor.current_text_with_pending(), "!date");
    }
    let mut draft = editor();
    let hidden = format!("!{}", "x".repeat(2048));
    draft.paste(hidden.clone());
    draft.key(key(KeyCode::Enter), true, Instant::now());
    let queued = draft.install(&mut editor().editor, true).unwrap();
    assert_eq!(queued.kind, crate::user_message::InputKind::Message);
    assert_eq!(queued.text, hidden);
}

#[test]
fn escape_or_a_protected_handoff_never_executes_a_merged_command() {
    for cancel in [false, true] {
        let mut draft = editor();
        draft.paste("/plan test".into());
        draft.key(key(KeyCode::Enter), true, Instant::now());
        assert!(draft.waiting());
        draft.paste("!".into());
        if cancel {
            draft.key(key(KeyCode::Esc), true, Instant::now());
        }
        let mut ready = editor();
        assert!(draft.install(&mut ready.editor, cancel).is_none());
        assert_eq!(
            ready.editor.input_kind(),
            crate::user_message::InputKind::Message
        );
        assert_eq!(ready.text().0, "/plan test\n!");
    }
}

#[test]
fn a_startup_image_probe_must_finish_before_submission() {
    let mut draft = editor();
    draft.paste("/tmp/picture.png".into());
    draft.key(key(KeyCode::Enter), true, Instant::now());
    assert!(!draft.waiting());
    let mut ready = editor();
    assert!(draft.install(&mut ready.editor, true).is_none());
    assert!(ready.editor.paste_pending());
    assert_eq!(ready.text().0, "/tmp/picture.png");
}

#[test]
fn a_startup_vim_change_and_the_insert_prefix_survive_handoff() {
    let mut draft = editor();
    draft.configure_editing(false, true);
    draft.paste("one two".into());
    let now = Instant::now();
    draft.key(key(KeyCode::Esc), true, now);
    for ch in "0dw".chars() {
        draft.key(key(KeyCode::Char(ch)), true, now);
    }
    let mut ready = editor();
    ready.configure_editing(false, true);
    assert!(draft.install(&mut ready.editor, true).is_none());
    assert_eq!(ready.text().0, "two");
    ready.editor.handle_key_event(key(KeyCode::Char('u')));
    assert_eq!(ready.text().0, "one two");
    let mut shell = editor();
    shell.configure_editing(false, true);
    shell.key(key(KeyCode::Char('!')), true, now);
    shell.paste("echo safe".into());
    shell.key(key(KeyCode::Enter), true, now);
    assert!(!shell.waiting());
}
