// Modified from OpenAI Codex rust-v0.93.0 (Apache-2.0).
// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! The editing keys, from the keymap's `editor` context (Codex's
//! `input_with_keymap`): emacs-style motions and kills, word moves, new
//! lines. Terminals that report control chords as C0 characters match the
//! same keys (the keymap reads them as Ctrl and the letter). A plain
//! character types itself.

use ratatui::crossterm::event::KeyCode;
use ratatui::crossterm::event::KeyEvent;
use ratatui::crossterm::event::KeyModifiers;

use super::TextArea;
use crate::key_hint::is_altgr;
use crate::keymap::{self, Action};

impl TextArea {
    pub fn input(&mut self, event: KeyEvent) {
        self.mouse = Default::default();
        if let Some(action) = Self::editor_action(&event) {
            self.apply_editor_action(action, is_ctrl(event, 'a') || is_ctrl(event, 'e'));
        } else if let KeyCode::Char(ch) = event.code {
            if (is_altgr(event.modifiers)
                || matches!(event.modifiers, KeyModifiers::NONE | KeyModifiers::SHIFT))
                && !ch.is_ascii_control()
            {
                self.insert_str(&ch.to_string());
            }
        }
    }

    pub(in crate::bottom_pane) fn editor_action(event: &KeyEvent) -> Option<Action> {
        let keymap = keymap::current();
        keymap::ACTIONS[Action::InsertNewline as usize..=Action::Yank as usize]
            .iter()
            .find(|s| keymap.matches(s.action, event))
            .map(|s| s.action)
    }

    pub(in crate::bottom_pane) fn apply_editor_action(&mut self, action: Action, cross_line: bool) {
        self.mouse = Default::default();
        match action {
            Action::InsertNewline => self.insert_str("\n"),
            Action::DeleteBackwardWord => self.delete_backward_word(),
            Action::DeleteBackward => self.delete_backward(1),
            Action::DeleteForwardWord => self.delete_forward_word(),
            Action::DeleteForward => self.delete_forward(1),
            Action::KillLineStart => self.kill_to_beginning_of_line(),
            Action::KillLineEnd => self.kill_to_end_of_line(),
            Action::KillLine => self.kill_current_line(),
            Action::Yank => self.yank(),
            Action::MoveWordLeft => self.set_cursor(self.beginning_of_previous_word()),
            Action::MoveWordRight => self.set_cursor(self.end_of_next_word()),
            Action::MoveLeft => self.move_cursor_left(),
            Action::MoveRight => self.move_cursor_right(),
            Action::MoveUp => self.move_cursor_up(),
            Action::MoveDown => self.move_cursor_down(),
            Action::MoveLineStart => self.move_cursor_to_beginning_of_line(cross_line),
            Action::MoveLineEnd => self.move_cursor_to_end_of_line(cross_line),
            _ => {}
        }
    }
}

fn is_ctrl(event: KeyEvent, letter: char) -> bool {
    event.code == KeyCode::Char(letter) && event.modifiers == KeyModifiers::CONTROL
}
