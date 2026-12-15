// Modified from OpenAI Codex rust-v0.93.0 (Apache-2.0).

use crate::interaction::{target_at, Press};
use ratatui::{
    crossterm::event::{KeyCode, MouseButton, MouseEvent, MouseEventKind},
    layout::Rect,
};
use std::cell::RefCell;

/// Generic scroll/selection state for a vertical list menu.
///
/// Encapsulates the common behavior of a selectable list that supports:
/// - Optional selection (None when list is empty)
/// - Wrap-around navigation on Up/Down
/// - Maintaining a scroll window (`scroll_top`) so the selected row stays visible
#[derive(Debug, Default, Clone)]
pub(crate) struct ScrollState {
    pub selected_idx: Option<usize>,
    pub scroll_top: usize,
    pub(super) controls: super::ActionButtons,
    pub(super) hits: RefCell<Vec<(Rect, Option<usize>)>>,
    pub(super) press: Press<usize>,
}

impl ScrollState {
    pub(super) fn cancel_press(&mut self) {
        self.press.cancel();
        self.controls.cancel();
    }
    pub fn new() -> Self {
        Self {
            selected_idx: None,
            ..Self::default()
        }
    }

    pub(super) fn position(&self, count: usize) -> String {
        format!("{}/{}", self.selected_idx.map_or(0, |i| i + 1), count)
    }

    pub(super) fn hover_targets(&self, out: &mut Vec<Rect>) {
        self.controls.hover_targets(out);
        out.extend(
            self.hits
                .borrow()
                .iter()
                .filter_map(|(rect, row)| row.map(|_| *rect)),
        );
    }

    pub(super) fn pointer(&mut self, mouse: MouseEvent, activate: KeyCode) -> Option<KeyCode> {
        let hit = target_at(&self.hits.borrow(), (mouse.column, mouse.row).into()).copied();
        let row = self.press.update(mouse, hit.flatten());
        if let Some(key) = self.controls.key(mouse) {
            return Some(key);
        }
        match mouse.kind {
            MouseEventKind::ScrollUp if hit.is_some() => Some(KeyCode::Up),
            MouseEventKind::ScrollDown if hit.is_some() => Some(KeyCode::Down),
            MouseEventKind::Up(MouseButton::Left) => {
                self.selected_idx = Some(row?);
                Some(activate)
            }
            _ => None,
        }
    }

    /// Clamp selection to be within the [0, len-1] range, or None when empty.
    pub fn clamp_selection(&mut self, len: usize) {
        // Filtering and asynchronous replacements can reuse a visible index.
        self.cancel_press();
        self.hits.get_mut().clear();
        self.controls.clear();
        self.selected_idx = match len {
            0 => None,
            _ => Some(self.selected_idx.unwrap_or(0).min(len - 1)),
        };
        if len == 0 {
            self.scroll_top = 0;
        }
    }

    /// Move selection up by one, wrapping to the bottom when necessary.
    pub fn move_up_wrap(&mut self, len: usize) {
        self.cancel_press();
        if len == 0 {
            self.selected_idx = None;
            self.scroll_top = 0;
            return;
        }
        self.selected_idx = Some(match self.selected_idx {
            Some(idx) if idx > 0 => idx - 1,
            Some(_) => len - 1,
            None => 0,
        });
    }

    /// Move selection down by one, wrapping to the top when necessary.
    pub fn move_down_wrap(&mut self, len: usize) {
        self.cancel_press();
        if len == 0 {
            self.selected_idx = None;
            self.scroll_top = 0;
            return;
        }
        self.selected_idx = Some(match self.selected_idx {
            Some(idx) if idx + 1 < len => idx + 1,
            _ => 0,
        });
    }

    /// Move selection by `by` rows, stopping at the first or the last one
    /// rather than wrapping around.
    pub fn move_by(&mut self, len: usize, by: isize) {
        self.cancel_press();
        if len == 0 {
            self.selected_idx = None;
            self.scroll_top = 0;
            return;
        }
        let current = self.selected_idx.unwrap_or(0).min(len - 1);
        self.selected_idx = Some(current.saturating_add_signed(by).min(len - 1));
    }

    /// Adjust `scroll_top` so that the current `selected_idx` is visible within
    /// the window of `visible_rows`.
    pub fn ensure_visible(&mut self, len: usize, visible_rows: usize) {
        if len == 0 || visible_rows == 0 {
            self.scroll_top = 0;
            return;
        }
        if let Some(sel) = self.selected_idx {
            if sel < self.scroll_top {
                self.scroll_top = sel;
            } else {
                let bottom = self.scroll_top + visible_rows - 1;
                if sel > bottom {
                    self.scroll_top = sel + 1 - visible_rows;
                }
            }
        } else {
            self.scroll_top = 0;
        }
    }
}

#[cfg(test)]
mod tests;
