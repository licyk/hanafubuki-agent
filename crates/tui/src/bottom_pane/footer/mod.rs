// Modified from OpenAI Codex rust-v0.93.0 (Apache-2.0).
// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! The bottom-pane footer renders transient hints under the composer.
//!
//! The footer is pure rendering: it formats `FooterProps` into `Line`s without mutating any state.
//! It intentionally does not decide *which* footer content should be shown; that is owned by the
//! `ChatComposer` (which selects a `FooterMode`) and by the `ChatWidget` (which decides when quit
//! or interrupt is allowed).
//!
//! The "press again to quit" hint is time-based rather than event-based; the owning widgets
//! schedule a redraw so it can expire even if the UI is otherwise idle.
//!
//! After a first Esc on an empty composer, the footer says a second one edits a previous message
//! (`FooterMode::EscHint`). The status line (`/statusline`) precedes the
//! shortcut and transcript-navigation hints; its counts are items of its own,
//! and a click on one opens what it counts. A draft written during a turn
//! shows the key that queues it; `?` expands the shortcuts below the status
//! line ([`shortcut_overlay`]). Codex's footer also shows the context window left, the collaboration
//! mode and its width-based collapse rules; those are not ported.

mod goal;
mod passive;
pub(crate) use passive::DraftHints;
mod shortcut_overlay;

use std::ops::Range;

pub(crate) use goal::GoalStatus;
pub(crate) use shortcut_overlay::ShortcutView;

use crate::appearance::{pieces_line, SideItem, StatusPieces, StatusRow, StatusSpan};
use crate::footer_hint::{Footer, Hint};
use crate::key_hint;
use crate::key_hint::KeyBinding;
use crate::keymap::{self, Action};
use crate::render::line_utils::prefix_lines;
use crate::terminal_hyperlinks::paint_line;
use crate::ui_consts::FOOTER_INDENT_COLS;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::Rect;
use ratatui::style::Stylize;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::widgets::Widget;
use unicode_width::UnicodeWidthStr;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum FooterTarget {
    Count(SideItem),
    Key(KeyBinding),
    Command(&'static str),
}

/// What the footer does when a line does not fit beside what shares it:
/// `wrap-left` keeps the right side on its row and moves the left side
/// below it, `wrap-all` moves both, `truncate` cuts the left side.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Overflow {
    WrapLeft,
    #[default]
    WrapAll,
    Truncate,
}

/// The rendering inputs for the footer area under the composer.
#[derive(Clone, Copy, Debug)]
pub(crate) struct FooterProps<'a> {
    pub(crate) mode: FooterMode,
    pub(crate) shortcut_view: ShortcutView,
    pub(crate) use_shift_enter_hint: bool,
    /// Which key the user must press again to quit.
    ///
    /// This is rendered when `mode` is `FooterMode::QuitShortcutReminder`.
    pub(crate) quit_shortcut_key: KeyBinding,
    /// Transcript navigation replaces the ordinary shortcut hints.
    pub(crate) navigation: Option<&'a Footer<KeyBinding>>,
    /// The status line's rows above the hints, each its left side and what
    /// sits at its right.
    pub(crate) rows: &'a [StatusRow],
    pub(crate) goal: Option<&'a GoalStatus>,
    /// A turn runs: a draft shows the key that queues it, and the
    /// shortcuts say that key queues.
    pub(crate) task_running: bool,
    /// Left opens the command center: the empty composer's row says so.
    pub(crate) agents_hint: bool,
    /// A second conversation (a side conversation, a subagent shown): the
    /// mode, the effort and the earlier messages are the main one's.
    pub(crate) second_conversation: bool,
    pub(crate) vim: Option<&'static str>,
    pub(crate) draft: DraftHints,
    /// Under WSL, whose terminal pastes text with Ctrl+V: the shortcuts
    /// show Ctrl+Alt+V for pasting an image.
    pub(crate) wsl: bool,
    /// Only controls actually painted in the last frame.
    pub(crate) hits: &'a std::cell::RefCell<Vec<(Rect, FooterTarget)>>,
    /// When a row does not fit beside the counts.
    pub(crate) overflow: Overflow,
}

/// Selects which footer content is rendered.
///
/// The current mode is owned by `ChatComposer`, which may override it based on transient state
/// (for example, showing `QuitShortcutReminder` only while its timer is active).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum FooterMode {
    /// Transient "press again to quit" reminder (Ctrl+C/Ctrl+D).
    QuitShortcutReminder,
    /// Multi-line shortcut overlay shown after pressing `?`.
    ShortcutOverlay,
    /// Base single-line footer when the composer is empty.
    ComposerEmpty,
    /// Base single-line footer when the composer contains a draft.
    ComposerHasDraft,
    /// After a first Esc on an empty composer: a second one browses the
    /// prompts to edit an earlier message.
    EscHint,
}

pub(crate) fn toggle_shortcut_mode(
    current: FooterMode,
    ctrl_c_hint: bool,
    is_empty: bool,
) -> FooterMode {
    if ctrl_c_hint && matches!(current, FooterMode::QuitShortcutReminder) {
        return current;
    }

    let base_mode = if is_empty {
        FooterMode::ComposerEmpty
    } else {
        FooterMode::ComposerHasDraft
    };

    match current {
        FooterMode::ShortcutOverlay | FooterMode::QuitShortcutReminder => base_mode,
        _ => FooterMode::ShortcutOverlay,
    }
}

pub(crate) fn reset_mode_after_activity(current: FooterMode) -> FooterMode {
    match current {
        FooterMode::ShortcutOverlay
        | FooterMode::QuitShortcutReminder
        | FooterMode::ComposerHasDraft
        | FooterMode::EscHint => FooterMode::ComposerEmpty,
        other => other,
    }
}

pub(crate) fn footer_height(props: FooterProps<'_>, width: u16) -> u16 {
    let rows = match props.mode {
        FooterMode::ShortcutOverlay => {
            shortcut_overlay::lines(&props, width.saturating_sub(FOOTER_INDENT_COLS as u16)).len()
                + laid_out_status_rows(props, width.saturating_sub(FOOTER_INDENT_COLS as u16)).len()
        }
        _ => wrapped_footer(props, width, u16::MAX).lines.len(),
    };
    rows as u16
}

/// Render footer content from `FooterProps`, indented like the composer.
pub(crate) fn render_footer(area: Rect, buf: &mut Buffer, props: FooterProps<'_>) {
    props.hits.borrow_mut().clear();
    if area.is_empty() {
        return;
    }
    let indent = (FOOTER_INDENT_COLS as u16).min(area.width);
    let content = Rect {
        x: area.x + indent,
        width: area.width - indent,
        ..area
    };
    if props.mode == FooterMode::ShortcutOverlay {
        let mut area = Rect {
            x: content.x,
            width: content.width,
            ..area
        };
        for status in laid_out_status_rows(props, area.width)
            .into_iter()
            .take(usize::from(area.height.saturating_sub(1)))
        {
            paint_line(
                buf,
                area.x,
                area.y,
                &pieces_line(&status.pieces),
                area.width,
            );
            record_row_hits(&mut props.hits.borrow_mut(), area, &status, area.width);
            area.y = area.y.saturating_add(1);
            area.height = area.height.saturating_sub(1);
        }
        return shortcut_overlay::render(&props, area, buf, goal_line(props));
    }
    let LayoutRows {
        lines,
        status,
        shortcuts,
    } = wrapped_footer(props, area.width, area.height);
    props
        .hits
        .borrow_mut()
        .extend(shortcuts.into_iter().filter_map(|(mut rect, key)| {
            rect.x += FOOTER_INDENT_COLS as u16;
            if rect.y >= area.height || rect.right() > area.width {
                return None;
            }
            rect.x += area.x;
            rect.y += area.y;
            Some((rect, FooterTarget::Key(key)))
        }));
    let width = content.width;
    for (row, placed) in &status {
        if *row < usize::from(area.height) {
            record_row_hits(
                &mut props.hits.borrow_mut(),
                Rect {
                    y: content.y + *row as u16,
                    ..content
                },
                placed,
                width,
            );
        }
    }
    Paragraph::new(prefix_lines(
        lines,
        " ".repeat(FOOTER_INDENT_COLS).into(),
        " ".repeat(FOOTER_INDENT_COLS).into(),
    ))
    .render(area, buf);
}

/// Where the pieces with a target landed on the row drawn at `area.y`, so a
/// click on one opens what it counts. A piece the row's width does not show
/// whole gets no hit box.
fn record_row_hits(hits: &mut Vec<(Rect, FooterTarget)>, area: Rect, row: &PlacedRow, width: u16) {
    for (range, target) in row.targets() {
        if range.end <= usize::from(width) {
            hits.push((
                Rect::new(
                    area.x + range.start as u16,
                    area.y,
                    (range.end - range.start) as u16,
                    1,
                ),
                target,
            ));
        }
    }
}

/// One status row as laid out: its pieces, in order.
#[derive(Clone)]
struct PlacedRow {
    pieces: StatusPieces,
}

impl PlacedRow {
    fn width(&self) -> usize {
        pieces_width(&self.pieces)
    }

    /// Where in the row's text each piece with a target sits, in columns:
    /// the piece's own text, after the separator it may carry.
    fn targets(&self) -> Vec<(Range<usize>, FooterTarget)> {
        let mut at = 0;
        let mut placed = Vec::new();
        for piece in &self.pieces {
            let width = piece.span.content.width();
            if let Some(target) = piece.target {
                let from = piece.span.content[..piece.target_from].width();
                placed.push((at + from..at + width, target));
            }
            at += width;
        }
        placed
    }
}

struct LayoutRows {
    lines: Vec<Line<'static>>,
    /// The status rows with pieces to click, by the line they landed on.
    status: Vec<(usize, PlacedRow)>,
    shortcuts: Vec<(Rect, KeyBinding)>,
}

fn wrapped_footer(props: FooterProps<'_>, width: u16, height: u16) -> LayoutRows {
    let width = width.saturating_sub(FOOTER_INDENT_COLS as u16).max(1);
    let hints_height = height.saturating_sub(props.rows.len() as u16).max(1);
    let hints = footer_hints(props, width, hints_height);
    let mut arranged: Vec<Line<'static>> = Vec::new();
    let mut placed = Vec::new();
    for row in laid_out_status_rows(props, width) {
        // A row wider than the footer wraps at its pieces' edges, each kept
        // whole; a piece keeps its target on the row that shows it.
        if row.width() <= usize::from(width) {
            placed.push((arranged.len(), row.clone()));
            arranged.push(pieces_line(&row.pieces));
            continue;
        }
        for wrapped in wrap_pieces(row, usize::from(width)) {
            placed.push((arranged.len(), wrapped.clone()));
            arranged.push(pieces_line(&wrapped.pieces));
        }
    }
    let first = arranged.len();
    arranged.extend(hints.lines);
    let last = arranged.len().saturating_sub(1);
    let position = place_goal(&mut arranged, width, props.overflow, goal_line(props));
    // Hints are already fitted. Only a status row above them may wrap.
    let mut shortcuts = hints.hits;
    shortcuts.retain_mut(|(rect, _)| {
        rect.y += first as u16;
        if let Some((row, left)) =
            position.filter(|(row, _)| *row == last && *row == usize::from(rect.y))
        {
            if arranged.len() > row + 1 {
                rect.y += 1;
            } else if usize::from(rect.right()) > left.saturating_sub(2) {
                return false;
            }
        }
        true
    });
    LayoutRows {
        lines: arranged,
        status: placed,
        shortcuts,
    }
}

/// A row wider than `width` as the rows it takes, broken at its pieces'
/// edges so no item is cut; a piece wider than the row has a row of its own.
/// A piece carrying a separator starts the row without it.
fn wrap_pieces(row: PlacedRow, width: usize) -> Vec<PlacedRow> {
    let mut rows = Vec::new();
    let mut pieces: StatusPieces = Vec::new();
    let mut at = 0;
    for mut piece in row.pieces {
        if at > 0 && at + piece.span.content.width() > width {
            rows.push(PlacedRow {
                pieces: std::mem::take(&mut pieces),
            });
            at = 0;
            // The separator belonged to the row before.
            if piece.target_from > 0 {
                let text = piece.span.content[piece.target_from..].to_string();
                piece.span.content = text.into();
                piece.target_from = 0;
            }
        }
        at += piece.span.content.width();
        pieces.push(piece);
    }
    if !pieces.is_empty() {
        rows.push(PlacedRow { pieces });
    }
    rows
}

/// Puts the goal at the last row's right edge, keeping that row where the
/// overflow rule says it goes; where the row ended up, and where its text
/// was cut.
fn place_goal(
    lines: &mut Vec<Line<'static>>,
    width: u16,
    overflow: Overflow,
    goal: Option<Line<'static>>,
) -> Option<(usize, usize)> {
    let goal = goal?;
    let previous = lines.len().saturating_sub(1);
    let width = usize::from(width);
    let start = width.saturating_sub(goal.width());
    let left = lines.last_mut()?;
    let used = left.width() + goal.width();
    if used + 2 <= width {
        left.push_span(" ".repeat(width - used));
        left.spans.extend(goal.spans);
        return Some((previous, start));
    }
    match overflow {
        Overflow::WrapLeft => {
            let left = std::mem::take(left);
            *lines.last_mut()? = goal;
            lines.push(left);
            Some((previous, 0))
        }
        Overflow::WrapAll => {
            lines.push(goal);
            Some((previous + 1, 0))
        }
        Overflow::Truncate => {
            let room = width.saturating_sub(goal.width() + 2);
            let mut row = Line::default();
            let mut used = 0;
            for span in std::mem::take(&mut left.spans) {
                if used >= room {
                    break;
                }
                let mut text = String::new();
                for ch in span.content.chars() {
                    let width_of = unicode_width::UnicodeWidthChar::width(ch).unwrap_or(0);
                    if used + width_of > room {
                        break;
                    }
                    text.push(ch);
                    used += width_of;
                }
                if text.is_empty() {
                    break;
                }
                row.spans.push(Span::styled(text, span.style));
            }
            let pad = width.saturating_sub(row.width() + goal.width());
            row.push_span(" ".repeat(pad));
            row.spans.extend(goal.spans);
            *lines.last_mut()? = row;
            Some((previous, start))
        }
    }
}

/// The status rows, each with its right side placed as the overflow rule
/// says; a row that does not fit becomes two.
fn laid_out_status_rows(props: FooterProps<'_>, width: u16) -> Vec<PlacedRow> {
    let mut rows = Vec::with_capacity(props.rows.len());
    for row in props.rows {
        if row.left.is_empty() && row.right.as_ref().is_none_or(|right| right.is_empty()) {
            continue;
        }
        place_right(&mut rows, row.clone(), width, props.overflow);
    }
    rows
}

/// Puts `row`'s right side at its right edge, keeping the left side where
/// the overflow rule says it goes; one row, or two when they do not fit.
fn place_right(rows: &mut Vec<PlacedRow>, row: StatusRow, width: u16, overflow: Overflow) {
    let left = row.left;
    let Some(right) = row.right.filter(|right| !right.is_empty()) else {
        rows.push(PlacedRow { pieces: left });
        return;
    };
    let width = usize::from(width);
    let right_width = pieces_width(&right);
    let left_width = pieces_width(&left);
    if left_width + right_width + 2 <= width {
        let mut row = left;
        row.push(StatusSpan::plain(
            " ".repeat(width - left_width - right_width).into(),
        ));
        row.extend(right);
        rows.push(PlacedRow { pieces: row });
        return;
    }
    match overflow {
        // The right side keeps the row, and the left side moves under it.
        Overflow::WrapLeft => {
            rows.push(PlacedRow { pieces: right });
            rows.push(PlacedRow { pieces: left });
        }
        // Both sides move: the right side keeps its own row, the left side
        // follows it.
        Overflow::WrapAll => {
            rows.push(PlacedRow { pieces: left });
            rows.push(PlacedRow { pieces: right });
        }
        // The left side is cut where the right side begins, and shares the
        // right side's row. A piece cut into loses its target: its text is
        // no longer what it counts.
        Overflow::Truncate => {
            let room = width.saturating_sub(right_width + 2);
            let (kept, _) = cut_to_width(left, room);
            let pad = width.saturating_sub(pieces_width(&kept) + right_width);
            let mut row = kept;
            row.push(StatusSpan::plain(" ".repeat(pad).into()));
            row.extend(right);
            rows.push(PlacedRow { pieces: row });
        }
    }
}

/// `pieces` cut to `room` columns: those kept whole, and the piece cut into,
/// its text kept to the room and its target dropped.
fn cut_to_width(pieces: StatusPieces, room: usize) -> (StatusPieces, Option<StatusSpan>) {
    let mut used = 0;
    let mut kept = Vec::new();
    for piece in pieces {
        let piece_width = piece.span.content.width();
        if used >= room {
            return (kept, Some(piece));
        }
        if used + piece_width > room {
            let mut text = String::new();
            for ch in piece.span.content.chars() {
                let width_of = unicode_width::UnicodeWidthChar::width(ch).unwrap_or(0);
                if used + width_of > room {
                    break;
                }
                text.push(ch);
                used += width_of;
            }
            if !text.is_empty() {
                kept.push(StatusSpan::plain(Span::styled(text, piece.span.style)));
            }
            return (kept, Some(piece));
        }
        used += piece_width;
        kept.push(piece);
    }
    (kept, None)
}

fn pieces_width(pieces: &[StatusSpan]) -> usize {
    pieces.iter().map(|piece| piece.span.content.width()).sum()
}

fn goal_line(props: FooterProps<'_>) -> Option<Line<'static>> {
    if matches!(
        props.mode,
        FooterMode::QuitShortcutReminder | FooterMode::EscHint
    ) {
        return None;
    }
    props.goal?.line(std::time::Instant::now())
}

fn render_footer_row(area: Rect, buf: &mut Buffer, left: Line<'static>, right: Line<'static>) {
    let right_width = right.width().min(usize::from(area.width)) as u16;
    let left_width = area.width.saturating_sub(right_width).saturating_sub(2);
    paint_line(buf, area.x, area.y, &left, left_width);
    paint_line(buf, area.right() - right_width, area.y, &right, right_width);
}

impl super::BottomPane {
    /// The footer count the pointer is on, when no view has the keys.
    pub(crate) fn footer_target_at(
        &self,
        mouse: ratatui::crossterm::event::MouseEvent,
    ) -> Option<FooterTarget> {
        if self.view_stack.last().is_some() {
            return None;
        }
        if let Some(status) = &self.status {
            if let Some(key) = crate::interaction::target_at(
                &status.controls.borrow(),
                (mouse.column, mouse.row).into(),
            ) {
                return Some(FooterTarget::Key(*key));
            }
        }
        if let Some(key) = crate::interaction::target_at(
            &self.pending_input.controls.borrow(),
            (mouse.column, mouse.row).into(),
        ) {
            return Some(FooterTarget::Key(*key));
        }
        self.composer.footer_target_at(mouse)
    }

    #[cfg(test)]
    pub(crate) fn set_footer_hits_for_test(&mut self, hits: Vec<(Rect, SideItem)>) {
        self.composer.set_footer_hits_for_test(hits);
    }

    pub(crate) fn selected_text(&self, point: Option<ratatui::layout::Position>) -> Option<&str> {
        if !self.view_stack.is_empty()
            || self.shortcut_help_open()
            || self.composer.history_search_active()
        {
            return None;
        }
        self.composer.selected_text(point)
    }

    pub(crate) fn clear_selection(&mut self) -> bool {
        self.composer.clear_selection()
    }

    pub(crate) fn handle_composer_mouse(
        &mut self,
        mouse: ratatui::crossterm::event::MouseEvent,
    ) -> Option<super::InputResult> {
        if !self.view_stack.is_empty()
            || self.composer.history_search_active()
            || self.shortcut_help_open()
        {
            return None;
        }
        if self.composer.handle_textarea_mouse(mouse) {
            return Some(super::InputResult::None);
        }
        self.composer.completion_mouse(mouse)
    }
}

/// The canonical FooterMode-to-text mapping.
fn footer_hints(props: FooterProps<'_>, width: u16, height: u16) -> Footer<KeyBinding> {
    if let Some(navigation) = props.navigation.filter(|_| {
        !matches!(
            props.mode,
            FooterMode::QuitShortcutReminder | FooterMode::EscHint
        )
    }) {
        let mut hints = navigation.clone();
        hints.truncate(usize::from(height));
        return hints;
    }
    let mut hints = match props.mode {
        FooterMode::QuitShortcutReminder => vec![Hint {
            line: Line::from(vec![props.quit_shortcut_key.into(), " again to quit".dim()]),
            action: Some(props.quit_shortcut_key),
            priority: 9,
        }],
        FooterMode::ComposerEmpty => {
            let mut items = Vec::new();
            if props.agents_hint {
                items.push(Hint::key(
                    "←",
                    "for agents",
                    Some(key_hint::plain(KeyCode::Left)),
                    2,
                ));
            }
            items.extend(Hint::bound(Action::ShowShortcuts, "for shortcuts", 6));
            items
        }
        FooterMode::ShortcutOverlay => unreachable!("the shortcut guide renders its own controls"),
        FooterMode::ComposerHasDraft => props.draft.hints(width),
        FooterMode::EscHint => vec![Hint {
            line: Line::from(vec![
                keymap::hint(Action::EditPrevious)
                    .unwrap_or(key_hint::plain(KeyCode::Esc))
                    .into(),
                " again to edit a previous message".dim(),
            ]),
            action: keymap::current().primary_stroke(Action::EditPrevious),
            priority: 9,
        }],
    };
    if let Some(mode) = props.vim.filter(|_| {
        matches!(
            props.mode,
            FooterMode::ComposerEmpty | FooterMode::ComposerHasDraft
        )
    }) {
        hints.insert(
            0,
            Hint {
                line: Line::from(mode.bold()),
                action: None,
                priority: 8,
            },
        );
    }
    Footer::fit(hints, width, height)
}

#[cfg(test)]
pub(super) fn install_shortcut_snapshot_keys() {
    // Keep OS-specific undo defaults out of the shared shortcut screenshots.
    let composer = [
        ("undo".into(), vec!["alt-z".into()]),
        ("redo".into(), vec!["alt-shift-z".into()]),
    ]
    .into();
    let (map, warnings) = keymap::Keymap::resolve(&[("composer".into(), composer)].into());
    assert!(warnings.is_empty(), "{warnings:?}");
    keymap::install(map);
}

#[cfg(test)]
mod tests;
