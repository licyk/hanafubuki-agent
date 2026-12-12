// Modified from OpenAI Codex e03a040551 (Apache-2.0).

use super::ChatComposer;
use crate::keymap::{self, Action};
use ratatui::{
    crossterm::event::{KeyCode, KeyEvent, MouseButton, MouseEvent, MouseEventKind},
    layout::Position,
};

impl ChatComposer {
    pub(crate) fn handle_textarea_mouse(&mut self, event: MouseEvent) -> bool {
        if self.attachment_mouse(event) {
            return true;
        }
        let area = self.textarea_area.get();
        if let MouseEventKind::Down(MouseButton::Left) = event.kind {
            if !area.contains((event.column, event.row).into()) {
                self.textarea.clear_selection();
                return false;
            }
            self.flush_pending_paste();
            self.edits.separate();
            self.history.cancel_pending_navigation();
            self.skill_completion_space = None;
        }
        let taken =
            self.textarea
                .mouse_input(area, &mut self.textarea_state.borrow_mut(), event, 3);
        if taken && matches!(event.kind, MouseEventKind::Down(_) | MouseEventKind::Up(_)) {
            self.sync_popups();
        }
        taken
    }

    pub(in crate::bottom_pane) fn selected_text(&self, point: Option<Position>) -> Option<&str> {
        if point.is_some_and(|p| !self.textarea_area.get().contains(p)) {
            return None;
        }
        Some(&self.textarea.text()[self.textarea.selected()?])
    }

    pub(in crate::bottom_pane) fn clear_selection(&mut self) -> bool {
        self.textarea.clear_selection()
    }

    pub(super) fn replace_selection(&mut self) {
        let Some(range) = self.textarea.selected() else {
            return;
        };
        let elements = self.textarea.element_payloads();
        self.textarea.replace_range(range, "");
        self.reconcile_deleted_elements(elements);
    }

    pub(super) fn edit_selection(&mut self, key: KeyEvent) -> bool {
        let Some(range) = self.textarea.selected() else {
            return false;
        };
        let pressed = |action| keymap::matches(action, &key);
        let cut = [Action::KillLine, Action::KillLineStart, Action::KillLineEnd]
            .into_iter()
            .any(pressed);
        let delete = cut
            || [
                Action::DeleteForward,
                Action::DeleteBackward,
                Action::DeleteBackwardWord,
                Action::DeleteForwardWord,
            ]
            .into_iter()
            .any(pressed);
        if cut {
            self.remember_fragment(self.textarea.fragment(range));
        }
        if delete
            || pressed(Action::InsertNewline)
            || matches!(key.code,KeyCode::Char(ch) if !ch.is_control()&&!crate::key_hint::has_ctrl_or_alt(key.modifiers))
        {
            self.replace_selection();
        }
        delete
    }
}

#[cfg(test)]
mod tests;
