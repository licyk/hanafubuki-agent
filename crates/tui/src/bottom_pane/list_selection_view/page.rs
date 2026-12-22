// Modified from OpenAI Codex rust-v0.93.0 (Apache-2.0).

use ratatui::{buffer::Buffer, layout::Rect, style::Stylize, text::Line, widgets::Widget};

use super::{ListSelectionView, SelectionViewParams, MAX_POPUP_ROWS};
use crate::app_event::AppEventSender;
use crate::bottom_pane::selection_popup_common::GenericDisplayRow;
use crate::bottom_pane::selection_popup_common::{start_index, visible_height};
use crate::line_truncation::truncate_line_with_ellipsis_if_overflow;

impl ListSelectionView {
    /// A searchable page of names without the popup surface or its row limit.
    pub(crate) fn new_page(params: SelectionViewParams, tx: AppEventSender) -> Self {
        let mut list = Self::new(params, tx);
        list.page_list = true;
        list.state.scroll_top = 0;
        list
    }

    pub(super) fn page_height(&self) -> u16 {
        let rows = u16::try_from(self.visible_len().max(1)).unwrap_or(u16::MAX);
        rows.saturating_add(1 + u16::from(self.is_searchable))
    }

    /// The rows the list draws at `width` when it is a page: every row the
    /// search leaves, however many there are. The area a page is given
    /// bounds what is drawn, and the wheel reaches the rest. A popup over
    /// the composer keeps [`MAX_POPUP_ROWS`], as every popup does.
    pub(super) fn page_rows_height(&self, width: u16) -> u16 {
        let rows_width = Self::rows_width(width);
        visible_height(&self.build_rows(rows_width), rows_width.saturating_add(1))
    }

    /// How many rows the list may draw: every row a page has, or the
    /// [`MAX_POPUP_ROWS`] a popup over the composer keeps.
    pub(super) fn row_limit(&self) -> usize {
        if self.plain_surface {
            usize::MAX
        } else {
            MAX_POPUP_ROWS
        }
    }

    /// Whether the fact columns have a header at `width`.
    pub(super) fn has_facts_header(&self, width: u16) -> bool {
        self.facts_header.is_some() && {
            let rows_width = Self::rows_width(width);
            let rows = self.build_rows(rows_width);
            self.facts_header(&rows, width).is_some()
        }
    }

    pub(super) fn visible_rows(&self, len: usize) -> usize {
        if self.page_list {
            let hits = self.state.hits.borrow();
            return if hits.is_empty() {
                len.max(1)
            } else {
                hits.len()
            };
        }
        MAX_POPUP_ROWS.min(len.max(1))
    }

    /// Page Up and Page Down: by the rows one screen shows, stopping at the
    /// list's ends rather than wrapping around.
    pub(super) fn page(&mut self, up: bool) {
        let len = self.visible_len();
        let step = self.visible_rows(len) as isize;
        self.state.move_by(len, if up { -step } else { step });
        let visible = self.visible_rows(len);
        self.state.ensure_visible(len, visible);
        self.skip_disabled(len, up);
    }

    pub(super) fn render_page_list(&self, area: Rect, buf: &mut Buffer) {
        let count = self.visible_len();
        let search = u16::from(self.is_searchable && area.height > 1);
        let position = u16::from(area.height > search + 1);
        if position > 0 {
            Line::from(self.state.position(count).dim()).render(area, buf);
        }
        if search > 0 {
            let query = if self.search_query.is_empty() {
                self.search_placeholder.as_deref().unwrap_or_default().dim()
            } else {
                self.search_query.as_str().into()
            };
            Line::from(query).render(Rect::new(area.x, area.y + position, area.width, 1), buf);
        }
        let top = position + search;
        let list = Rect::new(area.x, area.y + top, area.width, area.height - top);
        let mut hits = self.state.hits.borrow_mut();
        hits.clear();
        if count == 0 {
            Line::from("no matches".dim().italic()).render(list, buf);
            return;
        }
        let capacity = usize::from(list.height);
        let start = start_index(count, &self.state, capacity).min(count.saturating_sub(capacity));
        for (y, index) in (list.y..list.bottom()).zip(start..count) {
            let item = &self.items[self.filtered_indices[index]];
            let selected = self.state.selected_idx == Some(index);
            let arrow = if selected { "› " } else { "  " };
            let current = if item.is_current { " (current)" } else { "" };
            let label = Line::from(format!("{arrow}{}{current}", item.name));
            let label = truncate_line_with_ellipsis_if_overflow(label, usize::from(list.width));
            let row = Rect {
                y,
                height: 1,
                ..list
            };
            let enabled = !item.is_disabled && item.disabled_reason.is_none();
            if !enabled {
                label.dim()
            } else if selected {
                label.fg(crate::style::accent_color()).bold()
            } else {
                label
            }
            .render(row, buf);
            hits.push((row, enabled.then_some(index)));
        }
    }
}
