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

/// The wheel over the list moves the highlight three rows a step, as the
/// settings center's own lists do, and the window follows it; over the
/// gap under the rows it does nothing.
#[test]
fn the_wheel_over_the_list_moves_the_highlight_three_rows_a_step() {
    let (mut view, _receiver) = full_editor();
    let (lines, _) = drawn(&view, 100, 24);
    let row = row_of(&lines, "model-with-reasoning");
    point(&mut view, MouseEventKind::ScrollDown, 4, row);
    assert_eq!(view.selected, 3, "one step is three rows");
    point(&mut view, MouseEventKind::ScrollDown, 4, row);
    assert_eq!(view.selected, 6);
    point(&mut view, MouseEventKind::ScrollUp, 4, row);
    assert_eq!(view.selected, 3);
    // The title and the gap above the rows are not the list.
    point(
        &mut view,
        MouseEventKind::ScrollUp,
        4,
        row_of(&lines, "Configure Status Line"),
    );
    assert_eq!(view.selected, 3, "the wheel over the title does nothing");
    // The highlighted row is the one drawn: the window moved with it.
    for _ in 0..5 {
        point(&mut view, MouseEventKind::ScrollDown, 4, row);
    }
    assert_eq!(view.selected, 18);
    let (lines, _) = drawn(&view, 100, 24);
    assert!(
        lines.iter().any(|line| line.trim_start().starts_with("›")),
        "the highlighted row is drawn after the wheel: {lines:?}"
    );
    assert!(
        !lines
            .iter()
            .any(|line| line.contains("model-with-reasoning")),
        "the first rows scrolled out: {lines:?}"
    );
}

/// The colour stages are a page of their own in the breadcrumbs, and show
/// the item in the colour the highlight is on; the list is the command's
/// page itself.
#[test]
fn the_colour_stages_are_a_subpage_and_preview_the_highlighted_colour() {
    let (mut view, _receiver) = full_editor();
    assert_eq!(view.subpage(), None, "the list is the command's page");
    press(&mut view, KeyCode::Char('c'));
    assert_eq!(view.subpage(), Some("Status line colour"));
    let (lines, painted) = drawn(&view, 80, 24);
    assert!(!painted, "the colour page keeps the composer's background");
    assert!(
        lines.iter().any(|line| line.contains("██")),
        "each colour has a swatch: {lines:?}"
    );
    // Down from the typed entry is `black`; the preview shows the item in
    // it, dimmed never: the line is drawn with the swatch's colour.
    press(&mut view, KeyCode::Down);
    let Stage::Colour { list, .. } = &view.stage else {
        panic!("still the colour page");
    };
    assert_eq!(list.selected_index(), Some(1));
    let (lines, _) = drawn(&view, 80, 24);
    let preview = view.preview_area.get();
    assert!(!preview.is_empty(), "the preview has its rows");
    assert!(
        lines[preview.y as usize].contains("model"),
        "the preview names the item: {lines:?}"
    );
    // Enter on a named colour chooses it and returns to the list, where
    // the item now has it.
    press(&mut view, KeyCode::Enter);
    assert!(matches!(view.stage, Stage::List));
    assert_eq!(view.subpage(), None);
    assert_eq!(
        view.rows[0].colour,
        Colour::Palette("black".to_string()),
        "the item takes the colour the highlight was on"
    );
    // Enter on the typed entry opens the form, a page of the same name.
    press(&mut view, KeyCode::Char('c'));
    assert!(matches!(view.stage, Stage::Colour { .. }));
    assert_eq!(view.subpage(), Some("Status line colour"));
    press(&mut view, KeyCode::Enter);
    assert!(matches!(view.stage, Stage::ColourText { .. }));
    assert_eq!(view.subpage(), Some("Status line colour"), "the form too");
    press(&mut view, KeyCode::Esc);
    assert!(matches!(view.stage, Stage::List));
    assert_eq!(view.subpage(), None, "Esc returns to the command's page");
}

/// The colour list is a page: it lays out to the rows the terminal has,
/// not to a popup's eight, so a long list fills the page and scrolls
/// within it while its title stays.
#[test]
fn the_colour_list_fills_the_page_and_keeps_its_title() {
    let (mut view, _receiver) = full_editor();
    press(&mut view, KeyCode::Char('c'));
    let (short, _) = drawn(&view, 80, 12);
    assert!(
        short.iter().any(|line| line.contains("Status line colour")),
        "the title shows on a short terminal: {short:?}"
    );
    let (tall, _) = drawn(&view, 80, 40);
    let colours = tall.iter().filter(|line| line.contains("██")).count();
    assert!(
        colours > 8,
        "more than a popup's eight rows show on a tall terminal: {tall:?}"
    );
    assert!(
        tall.iter().any(|line| line.contains("Status line colour")),
        "and the title still shows: {tall:?}"
    );
}
