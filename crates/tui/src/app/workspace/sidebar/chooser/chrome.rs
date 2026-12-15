// Modified from OpenAI Codex cf3ff1530d82 (Apache-2.0).
//! Chooser framing and its painted shortcut targets.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Stylize;
use ratatui::text::Line;
use ratatui::widgets::{Paragraph, Widget};

use super::{Choice, FooterAction};
use crate::footer_hint::{Footer, Hint};
use crate::keymap::{self, Action};
use crate::sidebar_files::{FileTarget, ListingNotice};
use crate::text_formatting::strip_terminal_controls;

/// Leaves the tab strip's left margin and the scroll arrows' right margin.
pub(super) fn body_row(area: Rect, y: u16) -> Rect {
    Rect::new(area.x.saturating_add(1), y, area.width.saturating_sub(3), 1)
}

fn paint_offset(area: Rect, buf: &mut Buffer, top: usize, offset: usize, line: Line<'_>) {
    let Some(row) = offset.checked_sub(top) else {
        return;
    };
    if (1..usize::from(area.height)).contains(&row) {
        let mut rect = body_row(area, area.y + row as u16);
        rect.width = rect.width.saturating_sub(1);
        line.render(rect, buf);
    }
}

/// A fetching or error notice shares the row between the title and the list.
pub(super) fn header(area: Rect, buf: &mut Buffer, top: usize, status: Option<&ListingNotice>) {
    paint_offset(area, buf, top, 2, Line::from("Open in sidebar").bold());
    if let Some(notice) = status {
        let line = match notice {
            ListingNotice::Failed(message) => Line::from(strip_terminal_controls(message)).red(),
            ListingNotice::Loading(message) => {
                Line::from(*message).style(crate::style::workspace().secondary)
            }
        };
        paint_offset(area, buf, top, 3, line);
    }
}

pub(super) fn waiting(area: Rect, buf: &mut Buffer) {
    let width = usize::from(body_row(area, area.y).width.saturating_sub(1).max(1));
    for (index, text) in textwrap::wrap(
        "You can start a side chat after your first message in the main chat.",
        width,
    )
    .into_iter()
    .enumerate()
    {
        paint_offset(area, buf, 0, 4 + index, Line::from(text).dim());
    }
}

pub(super) fn arrows(area: Rect, buf: &mut Buffer, has_above: bool, has_below: bool) {
    if area.width < 3 || area.height <= 1 {
        return;
    }
    for (visible, y, arrow) in [
        (has_above, area.y + 1, "↑"),
        (has_below, area.bottom() - 1, "↓"),
    ] {
        if visible {
            Line::from(arrow)
                .dim()
                .render(Rect::new(area.right() - 2, y, 1, 1), buf);
        }
    }
}

pub(super) enum Mode<'a> {
    Browse {
        choice: Option<&'a Choice>,
        movement: bool,
    },
    Path,
}

pub(super) fn footer(area: Rect, focused: bool, mode: Mode<'_>) -> Footer<FooterAction> {
    use FooterAction as A;
    let map = keymap::current();
    let mut hints = Vec::new();
    if !focused {
        if let Some(keys) = map.primary_label(Action::FocusPaneRight) {
            hints.push(Hint::key(&keys, "focus", Some(A::Focus), 8).grouped());
        }
    }
    if let Some(keys) = map.primary_label(Action::ShowShortcuts) {
        hints.push(Hint::control(focused, &keys, "help", A::Help, 6).grouped());
    }
    let back = Hint::control(focused, "Esc", "back", A::Back, 9);
    match mode {
        Mode::Path => {
            hints.push(back.grouped());
            if focused {
                hints.push(Hint::keys([("↑", A::Up), ("↓", A::Down)], "scroll", 1));
            }
        }
        Mode::Browse { choice, movement } => {
            if choice.is_some() {
                hints.push(Hint::control(focused, "Enter", "open", A::Open, 7).grouped());
            }
            hints.push(back.grouped());
            match choice {
                Some(Choice::File(FileTarget::Directory(_) | FileTarget::Document { .. })) => {
                    hints.push(Hint::control(focused, "p", "path", A::Path, 4).grouped())
                }
                Some(Choice::Chat(_)) => {
                    hints.push(Hint::control(focused, "Del", "archive", A::Archive, 4).grouped())
                }
                _ => {}
            }
            if focused && movement {
                hints.push(Hint::keys([("↑", A::Up), ("↓", A::Down)], "move", 2));
            }
            if let Some(keys) = map.primary_label(Action::HidePane) {
                hints.push(Hint::key(&keys, "hide pane", Some(A::Hide), 3).grouped());
            }
        }
    }
    // Leave the tab strip and one content row whenever they fit.
    let available = area
        .height
        .saturating_sub(2)
        .max(u16::from(area.height > 1));
    Footer::fit_keys(hints, body_row(area, area.y).width, available)
}

pub(super) fn paint_footer(
    area: &mut Rect,
    buf: &mut Buffer,
    footer: Footer<FooterAction>,
) -> Vec<(Rect, FooterAction)> {
    let height = footer.height();
    area.height -= height;
    let rect = Rect {
        height,
        ..body_row(*area, area.bottom())
    };
    footer.paint(rect, buf)
}

fn path_lines(path: &str, width: usize) -> Vec<String> {
    use unicode_segmentation::UnicodeSegmentation;
    use unicode_width::UnicodeWidthStr;
    let mut lines = Vec::new();
    let mut line = String::new();
    let mut used = 0;
    for part in path.split_inclusive(['/', '\\']) {
        if used > 0 && used + part.width() > width {
            lines.push(std::mem::take(&mut line));
            used = 0;
        }
        for g in part.graphemes(true) {
            if used > 0 && used + g.width() > width {
                lines.push(std::mem::take(&mut line));
                used = 0;
            }
            used += g.width();
            line.push_str(g);
        }
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}

pub(super) fn file_path(area: Rect, buf: &mut Buffer, path: &str, top: &mut usize) -> usize {
    let inset = if area.height >= 5 { 2 } else { 1 };
    let mut body = body_row(area, area.y.saturating_add(inset));
    body.height = area.height.saturating_sub(inset);
    if body.is_empty() {
        return 0;
    }
    let header_rows = u16::from(body.height > 2) * 2;
    let height = usize::from(body.height - header_rows);
    let path = strip_terminal_controls(path);
    let rows = path_lines(&path, usize::from(body.width));
    *top = (*top).min(rows.len().saturating_sub(height));
    let mut lines = Vec::new();
    if header_rows > 0 {
        lines.extend([Line::from("File path").bold(), Line::default()]);
    }
    arrows(area, buf, *top > 0, *top + height < rows.len());
    lines.extend(rows.into_iter().skip(*top).take(height).map(Line::from));
    Paragraph::new(lines).render(body, buf);
    height
}
