// Modified from OpenAI Codex 57a808a392 (Apache-2.0).
// Use the Agent's bounded history read instead of Codex's per-entry lookups.

use ratatui::crossterm::event::{KeyEvent, KeyEventKind};

use super::ChatComposer;
use crate::app_event::AppEvent;
use crate::keymap::{self, Action};

impl ChatComposer {
    pub(super) fn can_navigate_history(&self) -> bool {
        if self.prefix == super::Prefix::Inline {
            return false;
        }
        let text = self.textarea.text();
        let cursor = self.textarea.cursor();
        // History treats Vim's final block as the insertion point after it.
        let end = self.vim.normal() && cursor == self.textarea.prev_atomic_boundary(text.len());
        if self.prefix == super::Prefix::Shell {
            let logical = if cursor == 0 {
                0
            } else if end {
                text.len() + 1
            } else {
                cursor + 1
            };
            self.history
                .should_handle_navigation(&format!("!{text}"), logical)
        } else {
            self.history
                .should_handle_navigation(text, if end { text.len() } else { cursor })
        }
    }

    pub(super) fn navigate_history(&mut self, key: &KeyEvent) -> bool {
        key.kind != KeyEventKind::Release
            && self.navigate_direction(keymap::matches(Action::HistoryPrevious, key))
    }

    pub(super) fn navigate_direction(&mut self, previous: bool) -> bool {
        if self.is_in_paste_burst() || !self.can_navigate_history() {
            return false;
        }
        let entry = if previous {
            if self.history.request_stored_read() {
                self.app_event_tx.send(AppEvent::ReadRecentMessages);
            }
            self.history.navigate_up()
        } else {
            self.history.navigate_down()
        };
        if let Some(entry) = entry {
            self.show_recalled(entry);
        }
        // At the oldest/newest boundary retain the draft and cursor.
        true
    }

    fn show_recalled(&mut self, entry: crate::user_message::UserMessage) {
        self.set_message(entry);
        if self.vim.normal() {
            self.textarea.set_cursor(
                self.textarea
                    .prev_atomic_boundary(self.textarea.text().len()),
            );
        }
        let prefix = if self.prefix == super::Prefix::Shell {
            "!"
        } else {
            ""
        };
        self.history
            .set_recalled_text(format!("{prefix}{}", self.textarea.text()));
        self.sync_popups();
    }

    pub(crate) fn on_recent_messages(&mut self, messages: Vec<crate::user_message::UserMessage>) {
        if self.is_in_paste_burst() || !self.can_navigate_history() {
            self.history.cancel_pending_navigation();
        }
        if let Some(result) = self.history.on_stored_read(messages) {
            self.apply_history_search_result(result);
        }
        if let Some(entry) = self.history.resume_navigation() {
            self.show_recalled(entry);
        }
    }
}

#[cfg(test)]
mod tests;
