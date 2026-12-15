// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! The terminal-mode transcript (`Ctrl+T`): the session's cells in the
//! compact presentation, whose controls show an entry's details (a click on
//! the control or the header, F4, the thinking shortcut for every thinking), the live ones
//! changing in place among them, in a transcript view on
//! the alternate screen; a second `Ctrl+T` shows them all in detail, a third
//! closes it. The view does the scrolling, selection, search and copying;
//! this adds the pager's chrome and keys. The app holds back the scrollback
//! until the overlay closes.
//!
//! While the app browses the prompts to edit an earlier message
//! (`app::backtrack`), it takes the overlay's browsing keys, highlights the
//! chosen prompt and puts its own hints in place of the overlay's. Codex's
//! named bookmarks and select-mode entry key are not here.

use std::sync::Arc;

use ratatui::crossterm::event::{KeyEventKind, MouseEvent};

use super::*;
use crate::history_cell::{
    insert_before, splice_stream, stream_span, HistoryCell, HistoryRenderMode, StreamId,
};
use crate::transcript_view::{TranscriptView, ViewAction};

const TITLE: &str = "/ T R A N S C R I P T";

pub(crate) struct TranscriptOverlay {
    view: Box<TranscriptView>,
    cells: Vec<Arc<dyn HistoryCell>>,
    content_area: Rect,
    controls: Vec<(Rect, KeyBinding)>,
    pub(crate) press: Press<KeyBinding>,
    /// What the last copy said, until the next action.
    notice: Option<String>,
    /// The browsing hints, in place of the overlay's.
    browsing: bool,
    is_done: bool,
}

impl TranscriptOverlay {
    pub(crate) fn new(cells: Vec<Arc<dyn HistoryCell>>, mode: HistoryRenderMode) -> Self {
        let mut view = Box::<TranscriptView>::default();
        view.set_presentation(false, mode);
        Self {
            view,
            cells,
            content_area: Rect::default(),
            controls: vec![],
            press: Press::default(),
            notice: None,
            browsing: false,
            is_done: false,
        }
    }

    pub(crate) fn regroup(&mut self, compact: bool) {
        self.cells = crate::history_cell::regroup_tools(&self.cells, compact);
    }

    pub(crate) fn insert_cell(&mut self, cell: Arc<dyn HistoryCell>) {
        self.cells.push(cell);
    }

    /// A stream's committed rows, before its tail entry.
    pub(crate) fn insert_cell_before(
        &mut self,
        cell: Arc<dyn HistoryCell>,
        tail: &Arc<dyn HistoryCell>,
    ) {
        insert_before(&mut self.cells, cell, tail);
    }

    /// `stream`'s cells give way to `cell`, the one of its Markdown.
    pub(crate) fn consolidate(&mut self, stream: StreamId, cell: Arc<dyn HistoryCell>) {
        if let Some(span) = stream_span(&self.cells, stream) {
            self.view.replace_entries(&self.cells, span.clone(), &cell);
            splice_stream(&mut self.cells, span, stream, cell);
        }
    }

    pub(crate) fn set_render_mode(&mut self, mode: HistoryRenderMode) {
        self.view.set_presentation(self.view.is_detailed(), mode);
    }

    pub(crate) fn set_presentation(&mut self, detailed: bool, mode: HistoryRenderMode) {
        self.view.set_presentation(detailed, mode);
    }

    pub(crate) fn is_detailed(&self) -> bool {
        self.view.is_detailed()
    }

    /// Highlights the entry at `index` and brings it into view; `jump`
    /// shows it from its top even when some of it is in view.
    pub(crate) fn highlight(&mut self, index: usize, jump: bool) {
        self.view.set_highlight(Some(index));
        if jump {
            self.view.jump_to_entry(&self.cells, index);
        } else {
            self.view.ensure_entry_visible(&self.cells, index);
        }
    }

    pub(crate) fn scroll(&mut self, rows: isize) {
        self.view.scroll(&self.cells, rows);
    }

    pub(crate) fn has_active_interaction(&self) -> bool {
        self.view.has_active_interaction()
    }

    pub(crate) fn set_browsing(&mut self, active: bool) {
        self.browsing = active;
    }

    /// Advances the view's search and an edge-scrolling drag; `true` when
    /// another frame is due soon.
    pub(crate) fn tick(&mut self, width: u16) -> bool {
        self.view.prepare_width(width);
        let scanning = self.view.advance_search(&self.cells);
        let dragging = self.view.tick_selection(&self.cells);
        scanning || dragging
    }

    pub(crate) fn set_notice(&mut self, notice: String) {
        self.notice = Some(notice);
    }

    /// Follows the latest output again, after a copy that asked for it.
    pub(crate) fn follow_latest(&mut self) {
        self.view.jump_to_latest();
    }

    pub(crate) fn is_done(&self) -> bool {
        self.is_done
    }

    pub(crate) fn render(&mut self, area: Rect, buf: &mut Buffer) -> Option<(u16, u16)> {
        self.controls.clear();
        Clear.render(area, buf);
        if area.is_empty() {
            self.content_area = Rect::default();
            return None;
        }
        let header = Rect {
            height: u16::from(area.height > 2),
            ..area
        };
        Span::from("/ ".repeat(area.width as usize / 2))
            .dim()
            .render(header, buf);
        TITLE.dim().render(header, buf);
        let available = area.height - header.height;
        let budget = available.saturating_sub(1).max(1);
        let (lines, caret) = if self.view.has_active_interaction() {
            self.view
                .footer(area.width, budget)
                .map(|f| (f.hints, f.cursor_column))
                .unwrap_or_else(|| (Footer::plain(vec![]), None))
        } else if self.browsing {
            (TranscriptView::browsing_footer(area.width, budget), None)
        } else {
            (self.navigation(area.width, budget), None)
        };
        let height = lines.height();
        self.content_area = Rect {
            height: available - height,
            y: header.bottom(),
            ..area
        };
        self.view.render(self.content_area, buf, &self.cells);
        let bottom = Rect {
            height,
            y: self.content_area.bottom(),
            ..area
        };
        self.controls = lines.paint(bottom, buf);
        caret.map(|column| (bottom.x + column, bottom.y))
    }

    fn navigation(&self, width: u16, height: u16) -> KeyFooter {
        let keys = keymap::current();
        let mut hints = pager_hints();
        for (action, label, priority) in [
            (Action::StartSelection, "select", 2),
            (Action::FindTranscript, "find", 3),
            (Action::CloseTranscript, "details", 5),
            (Action::Close, "close", 9),
        ] {
            if action == Action::CloseTranscript && self.view.is_detailed() {
                continue;
            }
            if let (Some(mut binding), Some(stroke)) =
                (keys.primary_label(action), keys.primary_stroke(action))
            {
                if action == Action::Close
                    && binding != "esc"
                    && keymap::matches(Action::Close, &KeyEvent::from(KeyCode::Esc))
                {
                    binding.push_str("/esc");
                }
                hints.push(Hint::keys([(binding, stroke)], label, priority));
            }
        }
        let mut footer = if height <= 1 {
            Footer::plain(vec![])
        } else if let Some(notice) = &self.notice {
            Footer::plain(vec![Line::from(notice.clone()).dim()])
        } else {
            self.view.status_hint(width)
        };
        footer.stack(Footer::fit_keys(hints, width, height - footer.height()));
        footer
    }

    pub(crate) fn handle_key(&mut self, key: KeyEvent) -> Option<ViewAction> {
        if key.kind == KeyEventKind::Release {
            return None;
        }
        self.notice = None;
        if self.view.has_active_interaction() {
            if let Some(action) = self.view.handle_key(key, &self.cells) {
                return Some(action);
            }
        }
        let page = self.content_area.height.max(2) as isize - 1;
        if is_ctrl_c(&key) {
            self.is_done = true;
            return Some(ViewAction::Changed);
        }
        let rows = match pager_action(&key) {
            Some(Action::CloseTranscript) if !self.view.is_detailed() => {
                let mode = self.view.mode();
                self.view.set_presentation(true, mode);
                return Some(ViewAction::Changed);
            }
            Some(Action::Close | Action::CloseTranscript) => {
                self.is_done = true;
                return Some(ViewAction::Changed);
            }
            Some(Action::ScrollUp) => -1,
            Some(Action::ScrollDown) => 1,
            Some(Action::PageDown) => page,
            Some(Action::PageUp) => -page,
            Some(Action::HalfPageDown) => page / 2,
            Some(Action::HalfPageUp) => -page / 2,
            Some(Action::JumpTop) => {
                self.view.jump_to_beginning(&self.cells);
                return Some(ViewAction::Changed);
            }
            Some(Action::JumpBottom) => {
                self.view.jump_to_latest();
                return Some(ViewAction::Changed);
            }
            _ if keymap::matches(Action::ToggleThinking, &key) => {
                self.view.toggle_thinking(&self.cells);
                return Some(ViewAction::Changed);
            }
            _ => return self.view.handle_key(key, &self.cells),
        };
        self.view.scroll(&self.cells, rows);
        Some(ViewAction::Changed)
    }

    pub(crate) fn collect_hover_targets(&self, targets: &mut Vec<Rect>) {
        targets.extend(self.controls.iter().map(|(r, _)| *r));
        self.view.collect_hover_targets(targets, false);
    }

    pub(crate) fn footer_mouse(&mut self, event: MouseEvent) -> Option<KeyEvent> {
        self.press
            .click(event, &self.controls)
            .map(KeyBinding::event)
    }

    pub(crate) fn handle_mouse(
        &mut self,
        event: MouseEvent,
        settings: crate::text_selection::MouseSettings,
        clipboard: &mut crate::clipboard::Clipboard,
    ) -> Option<ViewAction> {
        self.view
            .mouse_with_settings(event, &self.cells, settings, clipboard)
    }

    /// A paste goes into the search query while it is edited.
    pub(crate) fn handle_paste(&mut self, text: &str) -> bool {
        self.view.paste_search(text)
    }
}

#[cfg(test)]
mod tests;
