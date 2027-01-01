// Modified from OpenAI Codex e03a040551 (Apache-2.0).

use super::{ActivePopup, ChatComposer, InputResult};
use crate::keymap::{self, Action};
use ratatui::{
    crossterm::event::{KeyCode, KeyEvent, MouseButton, MouseEvent, MouseEventKind},
    layout::Position,
};

impl ChatComposer {
    pub(crate) fn hover_targets(&self, out: &mut Vec<ratatui::layout::Rect>) {
        out.extend(self.footer_hits.borrow().iter().map(|(r, _)| *r));
        if let Some(rect) = self.prediction_hint_rect() {
            out.push(rect);
        }
        if self.history_search_active()
            || self.footer_mode() == super::super::footer::FooterMode::ShortcutOverlay
        {
            return;
        }
        self.attachment_hover(out);
        self.completion_hover(out);
    }

    fn completion_hover(&self, out: &mut Vec<ratatui::layout::Rect>) {
        match &self.active_popup {
            ActivePopup::Command(p) => p.hover_targets(out),
            ActivePopup::Skill(p) => p.hover_targets(out),
            ActivePopup::Mention(p) => p.hover_targets(out),
            ActivePopup::None => {}
        }
    }

    /// Clicks accept the selected row even if submit or queue was rebound.
    /// Only keyboard events can fall through to sending an unmatched draft.
    pub(in crate::bottom_pane) fn completion_mouse(
        &mut self,
        mouse: MouseEvent,
    ) -> Option<InputResult> {
        let code = match &mut self.active_popup {
            ActivePopup::Command(p) => p.pointer_key(mouse),
            ActivePopup::Skill(p) => p.pointer_key(mouse),
            ActivePopup::Mention(p) => p.pointer_key(mouse),
            ActivePopup::None => return None,
        };
        if code.is_none() && mouse.kind == MouseEventKind::Down(MouseButton::Left) {
            let mut targets = Vec::new();
            self.completion_hover(&mut targets);
            if targets
                .iter()
                .any(|area| area.contains((mouse.column, mouse.row).into()))
            {
                return Some(InputResult::None);
            }
        }
        let code = code?;
        if !matches!(code, KeyCode::Enter | KeyCode::Tab) {
            self.dispatch_input_key(
                KeyEvent::new(code, ratatui::crossterm::event::KeyModifiers::NONE),
                std::time::Instant::now(),
            );
            return Some(InputResult::None);
        }
        if self.paste_pending() || self.is_in_paste_burst() {
            return Some(InputResult::None);
        }
        let input = self.direct_edit(|composer| match composer.active_popup {
            ActivePopup::Command(_) => composer
                .activate_command(code == KeyCode::Tab, false)
                .unwrap_or(InputResult::None),
            ActivePopup::Mention(_) | ActivePopup::Skill(_) => {
                composer.activate_mention();
                InputResult::None
            }
            ActivePopup::None => InputResult::None,
        });
        self.sync_popups();
        Some(input)
    }

    pub(crate) fn dragging(&self) -> bool {
        self.textarea.dragging()
    }

    pub(crate) fn cancel_drag(&mut self) {
        self.cancel_attachment_press();
        self.textarea.cancel_drag();
    }

    pub(crate) fn handle_textarea_mouse(&mut self, event: MouseEvent) -> bool {
        if self.attachment_mouse(event) {
            return true;
        }
        if self.prediction_mouse(event) {
            return true;
        }
        let area = self.textarea_area.get();
        if let MouseEventKind::Down(MouseButton::Left) = event.kind {
            if !area.contains((event.column, event.row).into()) {
                self.textarea.clear_selection();
                return false;
            }
            self.flush_pending_paste();
            self.finish_insert();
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
        if delete || pressed(Action::InsertNewline) || keymap::editor_char(&key).is_some() {
            self.replace_selection();
        }
        delete
    }
}

#[cfg(test)]
mod tests;
