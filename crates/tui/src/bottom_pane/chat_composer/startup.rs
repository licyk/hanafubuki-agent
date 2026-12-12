//! Text entry before a session and its commands are available.

use super::history_search::SavedDraft;
use super::{ChatComposer, TextArea, LARGE_PASTE_CHAR_THRESHOLD};
use crate::app_event::AppEventSender;
use crate::keymap::{self, Action};
use crate::render::renderable::Renderable;
use crate::user_message::UserMessage;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind};

pub(crate) struct StartupDraft {
    editor: ChatComposer,
    pending: Option<SavedDraft>,
}

impl StartupDraft {
    pub(crate) fn new(sender: AppEventSender) -> Self {
        Self {
            editor: ChatComposer::new(true, sender, false, "Type a message".into()),
            pending: None,
        }
    }

    pub(crate) fn editor(&mut self, can_submit: bool) -> &dyn Renderable {
        let hint = if self.waiting() {
            "esc cancel · ctrl+c quit".to_string()
        } else if can_submit && !self.text().0.trim_start().starts_with(['/', '!']) {
            format!(
                "{} send when ready · ctrl+c quit",
                keymap::current().label(Action::Submit)
            )
        } else {
            "ctrl+c quit".to_string()
        };
        self.editor
            .set_navigation_footer(Some(vec![crate::key_hint::hint_line(&hint)]));
        &self.editor
    }

    pub(crate) fn text(&self) -> (&str, usize) {
        (self.editor.textarea.text(), self.editor.textarea.cursor())
    }

    pub(crate) fn waiting(&self) -> bool {
        self.pending.is_some()
    }

    pub(crate) fn paste(&mut self, text: String) {
        self.editor.insert_paste(normalize_paste(&text), false);
    }

    pub(crate) fn key(&mut self, key: KeyEvent, can_submit: bool) {
        if key.code == KeyCode::Esc {
            self.cancel();
        } else if keymap::matches(Action::Submit, &key) {
            if can_submit && self.pending.is_none() && key.kind == KeyEventKind::Press {
                let text = self.editor.current_text_with_pending();
                let text = text.trim();
                if !text.is_empty() && !text.starts_with(['/', '!']) {
                    self.pending = Some(self.editor.take_draft(TextArea::new()));
                }
            }
        } else {
            self.editor.input_keeping_elements(key);
        }
    }

    pub(crate) fn cancel(&mut self) {
        if let Some(pending) = self.pending.take() {
            let edits = self.editor.take_draft(TextArea::new());
            self.editor.put_draft(pending);
            if !edits.textarea.is_empty() {
                let message = self.editor.draft_message();
                self.editor.put_draft(edits);
                self.editor.prepend_message(message);
            }
        }
    }

    /// Called only after the session reset, which would otherwise clear the draft.
    pub(crate) fn install(
        mut self,
        target: &mut ChatComposer,
        can_submit: bool,
    ) -> Option<UserMessage> {
        if !can_submit {
            self.cancel();
        }
        let message = self.pending.take().map(|pending| {
            target.put_draft(pending);
            let message =
                UserMessage::from_text(target.current_text_with_pending().trim().to_owned());
            target.history.record_local_submission(message.clone());
            message
        });
        if message.is_some() || !self.editor.is_empty() {
            let previous =
                (message.is_none() && !target.is_empty()).then(|| target.draft_message());
            target.put_draft(self.editor.take_draft(TextArea::new()));
            target.large_paste_counters = self.editor.large_paste_counters;
            if let Some(previous) = previous {
                target.prepend_message(previous);
            }
        }
        message
    }
}

pub(super) fn normalize_paste(pasted: &str) -> String {
    pasted.replace("\r\n", "\n").replace('\r', "\n")
}

impl ChatComposer {
    pub(super) fn insert_paste(&mut self, pasted: String, allow_images: bool) {
        let char_count = pasted.chars().count();
        if char_count > LARGE_PASTE_CHAR_THRESHOLD {
            let placeholder = self.next_large_paste_placeholder(char_count);
            self.textarea.insert_element(&placeholder);
            self.pending_pastes.push((placeholder, pasted));
        } else if !allow_images || char_count <= 1 || !self.paste_image_path(&pasted) {
            self.textarea.insert_str(&pasted);
        }
    }
}

#[cfg(test)]
mod tests;
