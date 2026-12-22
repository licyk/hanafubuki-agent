use std::sync::mpsc::{channel, Receiver};

use hanafubuki_agent_settings_types::AgentTuiPreferences;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyEvent, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;
use ratatui::style::Color;

use super::*;
use crate::app_event::{AppEvent, AppEventSender};
use crate::bottom_pane::BottomPaneView;
use crate::render::renderable::Renderable;

fn press(view: &mut StatusLineEditor, code: KeyCode) {
    view.handle_key_event(KeyEvent::new(code, KeyModifiers::NONE));
}

/// Every item on, so the list is long enough to scroll.
fn full_editor() -> (StatusLineEditor, Receiver<AppEvent>) {
    let all: Vec<String> = StatusLineItem::ALL
        .iter()
        .map(|item| item.id().to_string())
        .collect();
    let preferences = AgentTuiPreferences {
        status_line: all,
        ..AgentTuiPreferences::default()
    };
    let (tx, receiver) = channel();
    let appearance = Appearance::new(&preferences, "/work/project".to_string()).0;
    (
        StatusLineEditor::new(&appearance, AppEventSender::new(tx)),
        receiver,
    )
}

/// The editor's lines at `width`x`height`, and whether any cell was painted
/// with a background.
fn drawn(view: &StatusLineEditor, width: u16, height: u16) -> (Vec<String>, bool) {
    let area = Rect::new(0, 0, width, height);
    let mut buf = Buffer::empty(area);
    view.render(area, &mut buf);
    let lines = (0..height)
        .map(|row| {
            (0..width)
                .map(|column| buf[(column, row)].symbol().to_string())
                .collect::<String>()
                .trim_end()
                .to_string()
        })
        .collect();
    let painted = buf.content().iter().any(|cell| cell.bg != Color::Reset);
    (lines, painted)
}

fn mouse(kind: MouseEventKind, column: u16, row: u16) -> MouseEvent {
    MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    }
}

/// The pointer event as the chat widget routes it: the key a view draws
/// from it goes back into the view.
fn point(view: &mut StatusLineEditor, kind: MouseEventKind, column: u16, row: u16) {
    if let Some(key) = view.pointer_event(mouse(kind, column, row)) {
        view.handle_key_event(key);
    }
}

/// The line a row's text is first drawn on.
fn row_of(lines: &[String], text: &str) -> u16 {
    lines
        .iter()
        .position(|line| line.contains(text))
        .unwrap_or_else(|| panic!("{text:?} is drawn: {lines:?}")) as u16
}

fn enabled(view: &StatusLineEditor) -> Vec<bool> {
    view.rows.iter().map(|row| row.enabled).collect()
}

fn saved_palette(receiver: &Receiver<AppEvent>) -> Option<Vec<String>> {
    let events: Vec<AppearanceEvent> = receiver
        .try_iter()
        .filter_map(|event| match event {
            AppEvent::Appearance(event) => Some(event),
            _ => None,
        })
        .collect();
    let Some(AppearanceEvent::StatusLine { palette, .. }) = events.last() else {
        panic!("{events:?}");
    };
    palette.clone()
}

#[test]
fn no_stage_paints_a_background() {
    let (mut view, _receiver) = full_editor();
    let (_, painted) = drawn(&view, 80, 24);
    assert!(!painted, "the list");
    press(&mut view, KeyCode::Char('c'));
    let (_, painted) = drawn(&view, 80, 24);
    assert!(!painted, "the colour list");
    press(&mut view, KeyCode::Enter);
    let (_, painted) = drawn(&view, 80, 24);
    assert!(!painted, "the typed-colour form");
}

#[test]
fn a_hover_changes_nothing_and_a_click_toggles_once() {
    let (mut view, _receiver) = full_editor();
    drawn(&view, 80, 24);
    let before = enabled(&view);
    let (lines, _) = drawn(&view, 80, 24);
    let row = row_of(&lines, "model-with-reasoning");
    point(&mut view, MouseEventKind::Moved, 4, row);
    assert_eq!(enabled(&view), before, "a hover toggles nothing");
    point(&mut view, MouseEventKind::Down(MouseButton::Left), 4, row);
    assert_eq!(enabled(&view), before, "the press alone toggles nothing");
    point(&mut view, MouseEventKind::Up(MouseButton::Left), 4, row);
    assert!(!view.rows[1].enabled, "the release toggles the row");
    assert_eq!(view.selected, 1, "and moves the highlight to it");
    // Released over another row, the press toggles nothing.
    let below = row_of(&lines, "current-dir");
    point(&mut view, MouseEventKind::Down(MouseButton::Left), 4, row);
    point(&mut view, MouseEventKind::Up(MouseButton::Left), 4, below);
    assert!(!view.rows[1].enabled);
    assert!(view.rows[2].enabled);
}

#[test]
fn the_wheel_over_the_colour_list_moves_its_selection() {
    let (mut view, _receiver) = full_editor();
    press(&mut view, KeyCode::Char('c'));
    drawn(&view, 60, 12);
    let Stage::Colour { list, .. } = &view.stage else {
        panic!("the colour list is open");
    };
    let before = list.selected_index();
    let (lines, _) = drawn(&view, 60, 12);
    let row = row_of(&lines, "black");
    point(&mut view, MouseEventKind::ScrollDown, 4, row);
    let Stage::Colour { list, .. } = &view.stage else {
        panic!();
    };
    assert_ne!(list.selected_index(), before, "a wheel step moved it");
}

#[test]
fn the_list_scrolls_so_the_highlighted_row_shows() {
    let (mut view, _receiver) = full_editor();
    for _ in 0..16 {
        press(&mut view, KeyCode::Down);
    }
    assert_eq!(view.selected, 16);
    assert_eq!(view.rows[16].id, "used-tokens");
    let (lines, _) = drawn(&view, 60, 14);
    assert!(
        lines.iter().any(|line| line.contains("used-tokens")),
        "the highlighted row is drawn: {lines:?}"
    );
    assert!(
        !lines
            .iter()
            .any(|line| line.contains("model-with-reasoning")),
        "the rows above scrolled out: {lines:?}"
    );
    for _ in 0..16 {
        press(&mut view, KeyCode::Up);
    }
    let (lines, _) = drawn(&view, 60, 14);
    assert!(lines.iter().any(|line| line.contains("model")));
}

#[test]
fn a_narrow_list_puts_the_description_under_its_item() {
    let (view, _receiver) = full_editor();
    let (wide, _) = drawn(&view, 120, 30);
    let row = row_of(&wide, "[x] model ");
    assert!(
        wide[row as usize].contains("Current model name"),
        "{wide:?}"
    );
    let (narrow, _) = drawn(&view, 50, 30);
    let row = row_of(&narrow, "[x] model ");
    assert!(
        !narrow[row as usize].contains("Current model name"),
        "{narrow:?}"
    );
    assert!(
        narrow[row as usize + 1]
            .trim_start()
            .starts_with("Current model name"),
        "{narrow:?}"
    );
}

#[test]
fn the_preview_breaks_at_items_and_never_inside_one() {
    let (view, _receiver) = full_editor();
    let preview = view.preview(40);
    assert!(preview.len() > 1, "a long preview wraps");
    for line in &preview {
        assert!(line.width() <= 40, "{line:?}");
        assert!(
            !line
                .spans
                .first()
                .is_some_and(|span| span.content.starts_with(" · ")),
            "no row starts with a separator: {line:?}"
        );
    }
}

#[test]
fn the_typed_colour_is_the_first_choice_and_its_value_saves() {
    let (mut view, receiver) = full_editor();
    press(&mut view, KeyCode::Char('c'));
    press(&mut view, KeyCode::Enter);
    assert!(matches!(view.stage, Stage::ColourText { .. }));
    for ch in "#ff8800".chars() {
        press(&mut view, KeyCode::Char(ch));
    }
    // Enter on the field moves to the action; Enter there runs it.
    press(&mut view, KeyCode::Enter);
    press(&mut view, KeyCode::Enter);
    assert!(
        matches!(view.stage, Stage::List),
        "a colour closes the form"
    );
    press(&mut view, KeyCode::Enter);
    assert_eq!(
        saved_palette(&receiver).as_deref(),
        Some(&["model:#ff8800".to_string()][..])
    );
}

#[test]
fn a_typed_value_that_is_not_a_colour_stays_in_the_form() {
    let (mut view, _receiver) = full_editor();
    press(&mut view, KeyCode::Char('c'));
    press(&mut view, KeyCode::Enter);
    for ch in "not a colour".chars() {
        press(&mut view, KeyCode::Char(ch));
    }
    press(&mut view, KeyCode::Enter);
    press(&mut view, KeyCode::Enter);
    let Stage::ColourText { form } = &view.stage else {
        panic!("the form stays open");
    };
    assert!(form.error(COLOUR_FIELD).is_some());
}
