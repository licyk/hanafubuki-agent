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
//! shortcut and transcript-navigation hints. A draft written during a turn
//! shows the key that queues it; `?` expands the shortcuts below the status
//! line ([`shortcut_overlay`]). Codex's footer also shows the context window left, the collaboration
//! mode and its width-based collapse rules; those are not ported.

mod goal;
mod passive;
pub(crate) use passive::DraftHints;
mod shortcut_overlay;

pub(crate) use goal::GoalStatus;
pub(crate) use shortcut_overlay::ShortcutView;

use crate::appearance::{SideCount, SideItem};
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
use ratatui::text::Line;
use ratatui::widgets::Paragraph;
use ratatui::widgets::Widget;
use unicode_width::UnicodeWidthStr;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum FooterTarget {
    Count(SideItem),
    Key(KeyBinding),
    Command(&'static str),
}

/// What the footer shows beside the hints: the counts on the second row's
/// right, the status line's items placed on its left, and what happens when
/// a row does not fit.
#[derive(Clone, Debug, Default)]
pub(crate) struct FooterSides {
    pub(crate) counts: Vec<SideCount>,
    /// The status line's rows after the first, on the left, in order.
    pub(crate) further_rows: Vec<(Line<'static>, Option<Line<'static>>)>,
    pub(crate) right_status: Option<Line<'static>>,
    pub(crate) overflow: Overflow,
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
    /// Session information above the hints.
    pub(crate) status_line: Option<&'a Line<'static>>,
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
    /// The counts on the second row's right: terminals, agents, warnings.
    pub(crate) counts: &'a [SideCount],
    /// The status line's rows after the first, on the left, in order.
    pub(crate) further_rows: &'a [(Line<'static>, Option<Line<'static>>)],
    pub(crate) right_status: Option<&'a Line<'static>>,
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
                + status_rows(props, width.saturating_sub(FOOTER_INDENT_COLS as u16)).len()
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
    if props.mode == FooterMode::ShortcutOverlay {
        let indent = (FOOTER_INDENT_COLS as u16).min(area.width);
        let mut area = Rect {
            x: area.x + indent,
            width: area.width - indent,
            ..area
        };
        for status in status_rows(props, area.width)
            .into_iter()
            .take(usize::from(area.height.saturating_sub(1)))
        {
            paint_line(buf, area.x, area.y, &status, area.width);
            area.y = area.y.saturating_add(1);
            area.height = area.height.saturating_sub(1);
        }
        return shortcut_overlay::render(&props, area, buf, goal_line(props));
    }
    let LayoutRows {
        lines,
        counts,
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
    if let Some((row, left)) = counts.filter(|(row, _)| *row < usize::from(area.height)) {
        record_count_hits(area, props, row, left);
    }
    Paragraph::new(prefix_lines(
        lines,
        " ".repeat(FOOTER_INDENT_COLS).into(),
        " ".repeat(FOOTER_INDENT_COLS).into(),
    ))
    .render(area, buf);
}

/// Where each count landed, so a click on it opens what it counts: the
/// counts share the row their own text ends on.
fn record_count_hits(area: Rect, props: FooterProps<'_>, row: usize, left: usize) {
    let mut hits = props.hits.borrow_mut();
    let mut x = area.x + (FOOTER_INDENT_COLS + left) as u16;
    for (index, count) in props.counts.iter().enumerate() {
        let piece = count.text();
        let piece_width = piece.width() as u16;
        hits.push((
            Rect::new(x, area.y + row as u16, piece_width, 1),
            FooterTarget::Count(count.item),
        ));
        x = x.saturating_add(piece_width);
        if index + 1 < props.counts.len() {
            x = x.saturating_add(" · ".chars().count() as u16);
        }
    }
}

struct LayoutRows {
    lines: Vec<Line<'static>>,
    counts: Option<(usize, usize)>,
    shortcuts: Vec<(Rect, KeyBinding)>,
}
fn wrapped_footer(props: FooterProps<'_>, width: u16, height: u16) -> LayoutRows {
    let width = width.saturating_sub(FOOTER_INDENT_COLS as u16).max(1);
    let mut arranged = status_rows(props, width);
    let first = arranged.len();
    let hints = footer_hints(props, width, height.saturating_sub(first as u16).max(1));
    arranged.extend(hints.lines);
    let right = footer_right(props, width);
    let last = arranged.len().saturating_sub(1);
    let position = place_right(&mut arranged, width, props.overflow, right);
    // The right side can push the last hint down or clip it.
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
    let mut counts = None;
    let mut lines = Vec::with_capacity(arranged.len());
    for (row, line) in arranged.into_iter().enumerate() {
        if let Some((_, left)) = position.filter(|(index, _)| *index == row) {
            counts = Some((lines.len(), left));
        }
        if line.width() <= usize::from(width) {
            lines.push(line);
        } else {
            let before = lines.len();
            lines.extend(crate::wrapping::word_wrap_lines([line], usize::from(width)));
            // Hints are already fitted. Only a status row above them may wrap.
            for (rect, _) in &mut shortcuts {
                rect.y += lines.len().saturating_sub(before + 1) as u16;
            }
        }
    }
    LayoutRows {
        lines,
        counts,
        shortcuts,
    }
}

fn footer_right(props: FooterProps<'_>, width: u16) -> Option<Line<'static>> {
    let mut right = Line::default();
    for (index, count) in props.counts.iter().enumerate() {
        if index > 0 {
            right.spans.push(" · ".dim());
        }
        right.spans.push(count.text().dim());
    }
    if let Some(goal) = goal_line(props) {
        if !right.spans.is_empty() {
            right.spans.push(" · ".dim());
        }
        right.spans.extend(goal.spans);
    }
    (!right.spans.is_empty() && right.width() <= usize::from(width)).then_some(right)
}

fn status_rows(props: FooterProps<'_>, width: u16) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    if props.status_line.is_some() || props.right_status.is_some() {
        lines.push(props.status_line.cloned().unwrap_or_default());
        place_right(
            &mut lines,
            width,
            props.overflow,
            props.right_status.cloned(),
        );
    }
    for (left, right) in props.further_rows {
        lines.push(left.clone());
        place_right(&mut lines, width, props.overflow, right.clone());
    }
    lines
}

/// Puts `right` at the row's right edge, keeping the left row where the
/// overflow rule says it goes.
fn place_right(
    lines: &mut Vec<Line<'static>>,
    width: u16,
    overflow: Overflow,
    right: Option<Line<'static>>,
) -> Option<(usize, usize)> {
    let right = right?;
    let previous = lines.len().saturating_sub(1);
    let width = usize::from(width);
    let start = width.saturating_sub(right.width());
    let Some(left) = lines.last_mut() else {
        lines.push(right);
        return Some((0, 0));
    };
    let used = left.width() + right.width();
    if used + 2 <= width {
        left.push_span(" ".repeat(width - used));
        left.spans.extend(right.spans);
        return Some((previous, start));
    }
    match overflow {
        // The right side keeps the row, and the left side moves under it.
        Overflow::WrapLeft => {
            let left = std::mem::take(left);
            *lines.last_mut().expect("the row is there") = right;
            lines.push(left);
            Some((previous, 0))
        }
        // Both sides move: the right side keeps its own row, the left side
        // follows it.
        Overflow::WrapAll => {
            lines.push(right);
            Some((previous + 1, 0))
        }
        // The left side is cut where the right side begins, and shares the
        // right side's row.
        Overflow::Truncate => {
            let room = width.saturating_sub(right.width() + 2);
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
                row.spans
                    .push(ratatui::text::Span::styled(text, span.style));
            }
            let pad = width.saturating_sub(row.width() + right.width());
            row.push_span(" ".repeat(pad));
            row.spans.extend(right.spans);
            *lines.last_mut().expect("the row is there") = row;
            Some((previous, start))
        }
    }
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
    /// The footer's sides beside the hints, and what it does when a row does
    /// not fit beside them.
    pub(crate) fn set_counts(&mut self, sides: FooterSides) {
        self.composer.set_counts(sides);
        self.request_redraw();
    }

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
