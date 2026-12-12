// Modified from OpenAI Codex e03a040551 (Apache-2.0).

use super::*;
use crate::app_event::AppEventSender;
use ratatui::{buffer::Buffer, widgets::StatefulWidget};
use ratatui::{
    crossterm::event::{
        KeyModifiers,
        MouseButton::Left,
        MouseEventKind::{Down, Drag, ScrollUp, Up},
    },
    layout::Rect,
};

fn editor(text: &str) -> ChatComposer {
    let mut c = ChatComposer::new(
        true,
        AppEventSender::new(std::sync::mpsc::channel().0),
        false,
        String::new(),
    );
    c.set_text_content(text.into());
    c.textarea_area.set(Rect::new(2, 2, 40, 3));
    c
}
fn mouse(c: &mut ChatComposer, kind: MouseEventKind, column: u16, row: u16) {
    assert!(c.handle_textarea_mouse(MouseEvent {
        kind,
        column: column + 2,
        row: row + 2,
        modifiers: KeyModifiers::NONE
    }));
}
fn click(c: &mut ChatComposer, column: u16) {
    mouse(c, Down(Left), column, 0);
    mouse(c, Up(Left), column, 0);
}
fn key(c: &mut ChatComposer, code: KeyCode) {
    c.handle_key_event(KeyEvent::new(code, KeyModifiers::NONE));
}

#[test]
fn scrolling_keeps_the_insertion_point() {
    let mut c = editor("first\nsecond\nthird\nfourth");
    let end = c.textarea.cursor();
    let area = c.textarea_area.get();
    let mut buf = Buffer::empty(area);
    StatefulWidget::render(
        &c.textarea,
        area,
        &mut buf,
        &mut c.textarea_state.borrow_mut(),
    );
    assert_eq!(c.textarea_state.borrow().scroll, 1);
    mouse(&mut c, ScrollUp, 1, 0);
    assert_eq!(c.textarea.cursor(), end);
    assert_eq!(
        c.textarea
            .cursor_pos_with_state(area, *c.textarea_state.borrow()),
        None
    );
    key(&mut c, KeyCode::Left);
    assert_eq!(
        c.textarea
            .cursor_pos_with_state(area, *c.textarea_state.borrow()),
        Some((7, 4))
    );
}

#[test]
fn double_select_word_triple_logical_line_and_escape() {
    let mut c = editor("界 hello friend\nsecond");
    c.textarea_area.set(Rect::new(2, 2, 10, 3));
    click(&mut c, 5);
    assert_eq!(c.textarea.cursor(), "界 he".len());
    click(&mut c, 5);
    assert_eq!(c.selected_text(None), Some("hello"));
    click(&mut c, 5);
    assert_eq!(c.selected_text(None), Some("界 hello friend\n"));
    key(&mut c, KeyCode::Esc);
    assert_eq!(c.selected_text(None), None);
    assert_eq!(c.textarea.text(), "界 hello friend\nsecond");
}

#[test]
fn drag_right_to_left_over_wide_text_and_replace_undo() {
    let mut c = editor("0界e\u{301}🐱1");
    mouse(&mut c, Down(Left), 6, 0);
    mouse(&mut c, Drag(Left), 2, 0);
    mouse(&mut c, Up(Left), 1, 0);
    assert_eq!(c.selected_text(None), Some("界e\u{301}🐱"));
    c.handle_paste("abc".into());
    assert_eq!(c.textarea.text(), "0abc1");
    key(&mut c, KeyCode::F(7));
    assert_eq!(c.selected_text(None), Some("界e\u{301}🐱"));
    key(&mut c, KeyCode::Backspace);
    assert_eq!(c.textarea.text(), "01");
}

#[test]
fn a_paste_placeholder_is_selected_and_replaced_whole() {
    let mut c = editor("a ");
    c.handle_paste("a".repeat(1001));
    click(&mut c, 9);
    click(&mut c, 9);
    assert_eq!(c.selected_text(None), Some("[Pasted Content 1001 chars]"));
    key(&mut c, KeyCode::Char('好'));
    assert_eq!(c.current_text_with_pending(), "a 好");
    assert!(c.pending_pastes.is_empty());
    key(&mut c, KeyCode::F(7));
    assert_eq!(
        c.current_text_with_pending(),
        format!("a {}", "a".repeat(1001))
    );
}
