//! Scrollback's tail (the plan's §4.11): the newest entries not yet written
//! into the terminal's scrollback stay in the inline viewport above the
//! chat, where they change and expand in place as in Fullscreen, laid out by
//! the conversation's transcript view (`transcript_view::tail`).
//!
//! What leaves the tail is written from its top, in order, as it is shown:
//! - the oldest completed entries, once the tail would grow past its limit
//!   (60% of the screen, at least 8 rows). An entry without a control (an
//!   answer's lines) leaves in part, as far as needed; a live one never;
//! - the whole tail as it was, once a message of yours enters it, and when
//!   a session is opened in its place or the other conversation is shown
//!   (what has completed, then the rest as it completes);
//! - everything, live or not, when the interface quits.
//!
//! A resize does not write the tail: once the size holds, the scrollback is
//! cleared and what was written is written again for the new width
//! (`resize_reflow`), the tail staying as it is.
//!
//! During a turn the viewport does not get shorter, so the terminal is not
//! cleared for a shorter one: a collapsed entry leaves blank rows. The mouse
//! is taken while the tail shows a control or web link (`tui.scrollbackMouse`), and let
//! go at the first turn of the wheel until the next key or entry, so the
//! terminal's own scrolling works from the second.

use std::io::{self, Write};
use std::sync::Arc;
use std::time::Instant;

use hanafubuki_agent_settings_types::AgentScrollbackMouse;
use ratatui::backend::Backend;
use ratatui::crossterm::event::{MouseEvent, MouseEventKind};
use ratatui::layout::{Rect, Size};
use ratatui::text::Line;

use super::App;
use crate::history_cell::{plain_lines, HistoryCell, UserHistoryCell};
use crate::render::renderable::Renderable;
use crate::terminal_hyperlinks::{visible_lines, HyperlinkLine};
use crate::transcript_view::{TailEntry, TranscriptView};
use crate::tui::Tui;

/// The tail's share of the screen at most, and its least.
const TAIL_SHARE_PERCENT: u16 = 60;
const TAIL_MIN_ROWS: u16 = 8;

/// One conversation's tail.
#[derive(Default)]
pub(super) struct Tail {
    cells: Vec<Arc<dyn HistoryCell>>,
    /// The entries that still change, which only leave at exit.
    live: Vec<Arc<dyn HistoryCell>>,
    /// How many leading entries leave whatever the limit.
    flush: usize,
    /// Something was written above the tail, which its first entry is
    /// separated from.
    written: bool,
    /// The viewport's height so far this turn, which it does not go below.
    floor: u16,
    /// The screen's size at the last frame.
    size: Option<Size>,
}

impl Tail {
    pub(super) fn push(&mut self, cell: Arc<dyn HistoryCell>, live: bool) {
        if cell.as_any().is::<UserHistoryCell>() {
            self.flush = self.cells.len();
        }
        if live {
            self.live.push(Arc::clone(&cell));
        }
        self.cells.push(cell);
    }

    /// A stream's committed rows, before its tail entry, which never left
    /// before it: they leave first.
    pub(super) fn insert_before(
        &mut self,
        cell: Arc<dyn HistoryCell>,
        tail: &Arc<dyn HistoryCell>,
    ) {
        match self.cells.iter().position(|other| Arc::ptr_eq(other, tail)) {
            Some(index) => {
                if index < self.flush {
                    self.flush += 1;
                }
                self.cells.insert(index, cell);
            }
            None => self.push(cell, false),
        }
    }

    /// `cell` completed: it may leave.
    pub(super) fn complete(&mut self, cell: &Arc<dyn HistoryCell>) {
        self.live.retain(|live| !Arc::ptr_eq(live, cell));
    }

    /// Everything shown leaves at the next frame, as far as it has
    /// completed.
    pub(super) fn flush_all(&mut self) {
        self.flush = self.cells.len();
    }

    /// A session is opened in its place: what was live is not any more, and
    /// everything leaves.
    pub(super) fn finish(&mut self) {
        self.live.clear();
        self.flush_all();
    }

    /// The screen was cleared: nothing is shown, nothing was written.
    pub(super) fn clear(&mut self) {
        *self = Self::default();
    }

    /// Notes the screen's size at a frame: `true` when it changed since the
    /// last one, which lets the viewport's height go down again.
    pub(super) fn note_size(&mut self, size: Size) -> bool {
        let resized = self.size.replace(size).is_some_and(|last| last != size);
        if resized {
            self.floor = 0;
        }
        resized
    }

    /// Where in `cells`, the transcript, the tail begins: its first entry,
    /// or the one its first entry is the rest of. An entry the transcript
    /// no longer holds (a stream's rows it consolidated, a session's before
    /// another was opened) is not counted.
    pub(super) fn first_unwritten(&self, cells: &[Arc<dyn HistoryCell>]) -> usize {
        self.cells
            .iter()
            .filter_map(|cell| {
                let origin = cell
                    .as_any()
                    .downcast_ref::<Remainder>()
                    .map_or(cell, |rest| &rest.origin);
                cells.iter().rposition(|other| Arc::ptr_eq(other, origin))
            })
            .min()
            .unwrap_or(cells.len())
    }

    /// The tail again as `cells`, after the screen was cleared and the
    /// scrollback written anew (`written`: with rows), what it showed in
    /// part shown whole, its viewport free to be as short as it needs. What
    /// was to leave whatever the limit still does: what precedes your last
    /// message.
    pub(super) fn restart(&mut self, cells: &[Arc<dyn HistoryCell>], written: bool) {
        if self.flush > 0 {
            self.flush = cells
                .iter()
                .rposition(|cell| cell.as_any().is::<UserHistoryCell>())
                .unwrap_or(cells.len());
        }
        self.live
            .retain(|live| cells.iter().any(|cell| Arc::ptr_eq(cell, live)));
        self.cells = cells.to_vec();
        self.written = written;
        self.floor = 0;
    }

    pub(super) fn cells(&self) -> &[Arc<dyn HistoryCell>] {
        &self.cells
    }

    /// Takes what leaves the tail at `width` with at most `limit` rows
    /// (`None`: everything, live or not), as the lines to write; and lays
    /// out the entries that stay.
    pub(super) fn take(
        &mut self,
        view: &mut TranscriptView,
        width: u16,
        limit: Option<u16>,
        collecting: Option<&Arc<crate::history_cell::TurnTools>>,
    ) -> (Vec<HyperlinkLine>, Vec<TailEntry>) {
        let mut entries = view.measure_tail(&self.cells, width, self.written);
        let mut rows: usize = entries.iter().map(|entry| entry.rows).sum();
        let mut lines = Vec::new();
        while let Some(first) = entries.first().copied() {
            let flushing = limit.is_none() || self.flush > 0;
            let excess = limit.map_or(0, |limit| rows.saturating_sub(usize::from(limit)));
            if (!flushing && excess == 0) || (limit.is_some() && self.is_live(0)) {
                break;
            }
            // A native scrollback row cannot be folded after it is written.
            if !flushing
                && self.cells[0]
                    .as_any()
                    .downcast_ref::<crate::history_cell::TurnToolsSummary>()
                    .is_some_and(|marker| {
                        collecting.is_some_and(|turn| Arc::ptr_eq(turn, &marker.0))
                            || view.turn_expanded(&marker.0)
                    })
            {
                break;
            }
            let mut written = view.tail_lines(&self.cells, 0, self.written);
            self.written |= first.rows > 0;
            if !flushing && !first.control && excess < first.rows {
                let rest = written.split_off(excess);
                lines.extend(written);
                let origin = match self.cells[0].as_any().downcast_ref::<Remainder>() {
                    Some(remainder) => Arc::clone(&remainder.origin),
                    None => Arc::clone(&self.cells[0]),
                };
                self.cells[0] = Arc::new(Remainder { rows: rest, origin });
                entries[0].rows -= excess;
                break;
            }
            lines.extend(written);
            let cell = self.cells.remove(0);
            self.complete(&cell);
            entries.remove(0);
            rows -= first.rows;
            self.flush = self.flush.saturating_sub(1);
        }
        (lines, entries)
    }

    pub(super) fn regroup(&mut self, cells: &mut Vec<Arc<dyn HistoryCell>>, compact: bool) {
        let at = self.first_unwritten(cells);
        let mut rows = crate::history_cell::regroup_tools(&cells[..at], compact);
        let retained = crate::history_cell::regroup_tools(&cells[at..], compact);
        if self.flush > 0 {
            self.flush = retained
                .iter()
                .rposition(|c| c.as_any().is::<UserHistoryCell>())
                .unwrap_or(retained.len());
        }
        rows.extend(retained.iter().cloned());
        self.cells = retained;
        *cells = rows;
    }

    fn is_live(&self, index: usize) -> bool {
        self.cells
            .get(index)
            .is_some_and(|cell| self.live.iter().any(|live| {
            if Arc::ptr_eq(live,cell) { return true }
            let Some(row)=cell.as_any().downcast_ref::<crate::history_cell::ToolCallCell>() else {return false};
            live.as_any().downcast_ref::<crate::history_cell::LiveCell<crate::history_cell::ToolCallCell>>().is_some_and(|source|row.shares_members(&source.cell()))
        }))
    }
}

/// The rows of an entry the tail wrote in part that it still shows, laid
/// out as they were, and the entry, which a rewrite shows whole again.
#[derive(Debug)]
struct Remainder {
    rows: Vec<HyperlinkLine>,
    origin: Arc<dyn HistoryCell>,
}

impl HistoryCell for Remainder {
    fn display_lines(&self, _width: u16) -> Vec<Line<'static>> {
        visible_lines(self.rows.clone())
    }

    fn display_hyperlink_lines(&self, _width: u16) -> Vec<HyperlinkLine> {
        self.rows.clone()
    }

    fn compact_hyperlink_lines(&self, width: u16) -> Vec<HyperlinkLine> {
        self.display_hyperlink_lines(width)
    }

    fn transcript_hyperlink_lines(&self, width: u16) -> Vec<HyperlinkLine> {
        self.display_hyperlink_lines(width)
    }

    fn retained_hyperlink_lines(&self, width: u16, _detailed: bool) -> Vec<HyperlinkLine> {
        self.display_hyperlink_lines(width)
    }

    fn raw_lines(&self) -> Vec<Line<'static>> {
        plain_lines(self.display_lines(0))
    }

    fn is_stream_continuation(&self) -> bool {
        true
    }
}

/// Whether the mouse is the tail's.
#[derive(Default)]
pub(super) struct TailMouse {
    pub(super) setting: AgentScrollbackMouse,
    /// Let go at a turn of the wheel, until the next key or entry.
    pub(super) released: bool,
}

impl App {
    /// Scrollback's frame: writes what leaves the tail, then paints the
    /// tail and the chat below it.
    pub(super) fn draw_scrollback<B: Backend<Error = io::Error> + Write>(
        &mut self,
        tui: &mut Tui<B>,
    ) -> io::Result<()> {
        let size = tui.terminal.size()?;
        self.reflow_scrollback_if_due(tui, size)?;
        let chat_height = self.chat_widget.desired_height(size.width);
        if self.chat_widget.report_open() && chat_height >= size.height.saturating_sub(1) {
            // An inline history insertion needs its own scroll region. Keep the
            // transcript tail intact while a report occupies the whole viewport.
            let _ =
                tui.set_inline_mouse_capture(self.tail_mouse.setting == AgentScrollbackMouse::Tail);
            return tui.draw(size.height, |frame| {
                self.chat_widget.render(frame.area(), frame.buffer_mut());
                if let Some(notice) = &self.copy_notice {
                    notice.paint(frame.area(), frame.buffer_mut());
                }
            });
        }
        let restore = self.workspace.sidebar.hidden
            && size.width >= 4
            && size.height >= 2
            && self.tail_mouse.setting == AgentScrollbackMouse::Tail;
        let header_rows = u16::from(restore);
        let limit = tail_limit(size.height, chat_height.saturating_add(header_rows));
        let (lines, entries) = self.tail.take(
            &mut self.transcript_view,
            size.width,
            Some(limit),
            self.chat_widget.collecting_turn_details(),
        );
        if !lines.is_empty() {
            tui.insert_history_lines(lines);
        }
        let rows: usize = entries.iter().map(|entry| entry.rows).sum();
        let tail_height = u16::try_from(rows).unwrap_or(u16::MAX).min(limit);
        let mut height = tail_height
            .saturating_add(chat_height)
            .saturating_add(header_rows);
        if self.chat_widget.is_task_running() {
            height = height.max(self.tail.floor.min(size.height.saturating_sub(1)));
            self.tail.floor = height;
        } else {
            self.tail.floor = 0;
        }
        if self.chat_widget.welcome_needs_space() && size.width >= 64 && size.height >= 30 {
            height = size.height.saturating_sub(1);
        }
        let capture = self.tail_mouse.setting == AgentScrollbackMouse::Tail
            && (self.chat_widget.has_composer_prediction_hint()
                || !self.chat_widget.no_modal_or_popup_active()
                || (!self.tail_mouse.released
                    && (restore
                        || entries
                            .iter()
                            .any(|entry| entry.control || entry.has_web_links))));
        let _ = tui.set_inline_mouse_capture(capture);
        let cells = self.tail.cells();
        let view = &mut self.transcript_view;
        let chat_widget = &mut self.chat_widget;
        tui.draw(height, |frame| {
            let mut area = frame.area();
            self.workspace.sidebar.paint_restore(
                restore.then_some(Rect { height: 1, ..area }),
                frame.buffer_mut(),
            );
            if restore {
                area.y += 1;
                area.height = area.height.saturating_sub(1);
            }
            let chat_height = chat_height.min(area.height);
            let tail_area = Rect {
                height: area.height - chat_height,
                ..area
            };
            let chat_area = Rect::new(area.x, tail_area.bottom(), area.width, chat_height);
            view.render_tail(tail_area, frame.buffer_mut(), cells, &entries);
            if capture && chat_widget.no_modal_or_popup_active() {
                view.collect_hover_targets(&mut frame.hover_targets, false);
            }
            chat_widget.render(chat_area, frame.buffer_mut());
            frame.suppress_link_hover = !capture || chat_widget.modal_open();
            if capture {
                chat_widget.popup_hover(&mut frame.hover_targets);
            }
            frame.sidebar_image = chat_widget.take_attachment_placement();
            chat_widget.render_welcome(
                Rect::new(
                    area.x,
                    area.y,
                    area.width,
                    tail_area.height.saturating_add(1).min(area.height),
                ),
                frame.buffer_mut(),
                true,
            );
            if let Some(notice) = &self.copy_notice {
                notice.paint(
                    if chat_widget.no_modal_or_popup_active() {
                        chat_area
                    } else {
                        area
                    },
                    frame.buffer_mut(),
                );
            }
            if let Some((x, y)) = chat_widget.cursor_pos(chat_area) {
                frame.set_cursor_position((x, y));
                frame.insert_cursor = chat_widget.insert_cursor();
            }
        })?;
        if view.needs_animation() {
            self.schedule_frame(Instant::now() + crate::shimmer::live_interval());
        }
        // A command's view that panicked while drawn is gone from the next
        // frame, which its error cell schedules.
        self.chat_widget.reap_failed_views();
        // A stream lays out what it has not committed at the width drawn.
        self.chat_widget.sync_stream_width();
        Ok(())
    }

    /// The wheel lets the mouse go; a click toggles the control or the
    /// header under it.
    pub(super) fn handle_tail_mouse(&mut self, mouse: MouseEvent) {
        let changed = self.transcript_view.tail_mouse(self.tail.cells(), mouse);
        if matches!(
            mouse.kind,
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown
        ) {
            self.tail_mouse.released = true;
        }
        if changed || self.tail_mouse.released {
            self.schedule_frame(Instant::now());
        }
    }

    /// At exit, the tail is written whole, as it is shown.
    pub(super) fn write_tail_at_exit<B: Backend<Error = io::Error> + Write>(
        &mut self,
        tui: &mut Tui<B>,
    ) -> io::Result<()> {
        if self.mode.is_owned() || self.alt_screen_open() {
            return Ok(());
        }
        self.chat_widget.finish_welcome();
        self.draw_scrollback(tui)?;
        let width = tui.terminal.size()?.width;
        let (lines, _) = self.tail.take(&mut self.transcript_view, width, None, None);
        if lines.is_empty() {
            return Ok(());
        }
        tui.insert_history_lines(lines);
        self.draw_scrollback(tui)
    }
}

/// The most rows the tail shows before its oldest entries are written: a
/// share of the screen, at least a few rows, and always one row above the
/// viewport for the lines written into the scrollback.
fn tail_limit(screen_height: u16, chat_height: u16) -> u16 {
    let share = u16::try_from(u32::from(screen_height) * u32::from(TAIL_SHARE_PERCENT) / 100)
        .unwrap_or(u16::MAX);
    share
        .max(TAIL_MIN_ROWS)
        .min(screen_height.saturating_sub(1).saturating_sub(chat_height))
}

#[cfg(test)]
mod tests;
