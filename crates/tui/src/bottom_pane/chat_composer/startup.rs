// Modified from OpenAI Codex rust-v0.93.0 (Apache-2.0).
// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! Text entry before a session and its commands are available.

use super::draft::SavedDraft;
use super::paste_input::{normalize_paste, PasteTarget};
use super::{ChatComposer, InputKind, InputResult, TextArea};
use crate::app_event::AppEventSender;
use crate::keymap::{self, Action};
use crate::user_message::UserMessage;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use std::borrow::Cow;
use std::time::Instant;

pub(crate) struct StartupDraft {
    editor: ChatComposer,
    chords: keymap::ChordState,
    pending: Option<SavedDraft>,
    press: crate::interaction::Press<crate::bottom_pane::FooterTarget>,
}

impl StartupDraft {
    pub(crate) fn new(sender: AppEventSender) -> Self {
        Self {
            editor: ChatComposer::new(true, sender, false, "Type a message".into()),
            pending: None,
            press: Default::default(),
            chords: Default::default(),
        }
    }

    pub(crate) fn editor(&mut self, can_submit: bool, width: u16) -> &ChatComposer {
        use crate::footer_hint::{Footer, Hint};
        let mut hints = vec![];
        if let Some(mode) = self.editor.vim.label() {
            hints.push(Hint {
                line: crate::key_hint::hint_line(mode),
                action: None,
                priority: 1,
            });
        }
        if self.waiting() {
            hints.push(Hint::key(
                "esc",
                "cancel",
                Some(crate::key_hint::plain(KeyCode::Esc)),
                8,
            ));
        } else if can_submit && self.can_confirm() {
            hints.extend(Hint::bound(Action::Submit, "send when ready", 8));
        }
        hints.push(Hint::key(
            "ctrl+c",
            "quit",
            Some(crate::key_hint::ctrl(KeyCode::Char('c'))),
            9,
        ));
        self.editor.set_navigation_footer(Some(Footer::fit(
            hints,
            width.saturating_sub(crate::ui_consts::FOOTER_INDENT_COLS as u16),
            u16::MAX,
        )));
        &self.editor
    }

    pub(crate) fn mouse_key(
        &mut self,
        mouse: ratatui::crossterm::event::MouseEvent,
    ) -> Option<KeyEvent> {
        match self.press.click(mouse, &self.editor.footer_hits.borrow())? {
            crate::bottom_pane::FooterTarget::Key(key) => Some(key.event()),
            _ => None,
        }
    }

    pub(crate) fn cancel_press(&mut self) {
        self.press.cancel();
    }

    pub(crate) fn text(&self) -> (Cow<'_, str>, usize) {
        let area = &self.editor.textarea;
        if self.editor.input_kind() == InputKind::Shell {
            (Cow::Owned(format!("!{}", area.text())), area.cursor() + 1)
        } else {
            (Cow::Borrowed(area.text()), area.cursor())
        }
    }

    pub(crate) fn configure_editing(&mut self, disabled: bool, vim: bool) {
        self.editor.set_vim_enabled(vim);
        self.editor.set_disable_paste_burst(disabled);
    }

    fn can_confirm(&self) -> bool {
        let visible = self.editor.textarea.text();
        self.editor.input_kind() != InputKind::Shell
            && !self.editor.paste_pending()
            && (visible.starts_with('/') || !visible.trim_start().starts_with(['/', '!']))
    }

    pub(crate) fn waiting(&self) -> bool {
        self.pending.is_some()
    }

    pub(crate) fn paste(&mut self, text: String) {
        if self.editor.vim.search.input.is_some() {
            self.editor.handle_paste(text);
            return;
        }
        self.editor
            .direct_edit(|c| c.insert_paste(normalize_paste(&text), PasteTarget::Cursor));
        self.editor.paste_burst.clear_after_explicit_paste();
    }

    pub(crate) fn key(&mut self, key: KeyEvent, can_submit: bool, now: Instant) {
        if keymap::ignore_key(&key) {
            return;
        }
        let key = match self
            .chords
            .feed(&keymap::current(), &key, self.editor.vim_contexts(), now)
        {
            keymap::ChordStep::Pass => key,
            keymap::ChordStep::Complete(key) => key,
            _ => return,
        };
        if self.editor.vim_key(key, now)
            || self.editor.handle_edit_history_key(key)
            || self.editor.handle_paste_image_key(&key)
        {
            return;
        }
        let burst = &mut self.editor.paste_burst;
        if key.code == KeyCode::Esc {
            burst.clear_window_after_non_char();
            if !self.editor.cancel_paste() {
                self.cancel();
            }
        } else if keymap::matches(Action::Submit, &key) {
            if !self.editor.vim.enabled()
                && !self.editor.disable_paste_burst
                && key.code == KeyCode::Enter
                && burst.newline_should_insert_instead_of_submit(now)
            {
                burst.extend_window(now);
                self.editor.direct_edit(|c| c.textarea.insert_str("\n"));
            } else if can_submit
                && self.pending.is_none()
                && key.kind == KeyEventKind::Press
                && self.can_confirm()
                && !self.editor.current_text_with_pending().trim().is_empty()
            {
                self.editor.finish_insert();
                self.editor.vim.reset();
                self.pending = Some(self.editor.take_draft(TextArea::new()));
                self.editor.edits = Default::default();
            }
        } else {
            // Echo immediately while keeping the normal composer's protection
            // against Enter in a paste without terminal paste delimiters.
            if !self.editor.vim.enabled()
                && !self.editor.disable_paste_burst
                && matches!(key.code, KeyCode::Char(_))
                && !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
            {
                if burst.on_plain_char_no_hold(now).is_some() {
                    burst.extend_window(now);
                }
            } else {
                burst.clear_window_after_non_char();
            }
            self.editor.edit_key(key, now);
        }
    }

    pub(crate) fn cancel(&mut self) {
        if let Some(pending) = self.pending.take() {
            let edited = !self.editor.is_empty();
            let edits = self.editor.take_draft(TextArea::new());
            self.editor.put_draft(pending);
            if edited {
                let message = self.editor.draft_message();
                self.editor.put_draft(edits);
                self.editor.direct_edit(|c| c.prepend_message(message));
            }
        }
    }

    /// Called only after the session reset, which would otherwise clear the draft.
    pub(crate) fn install(
        mut self,
        target: &mut ChatComposer,
        can_submit: bool,
    ) -> Option<UserMessage> {
        if !can_submit || !target.is_empty() {
            self.cancel();
        }
        let message = self.pending.take().and_then(|pending| {
            target.put_draft(pending);
            match target.take_input(true, false) {
                InputResult::Queued(message) => Some(message),
                _ => None,
            }
        });
        if message.is_some() || !self.editor.is_empty() {
            // Setup may already have put an unsent CLI prompt in the
            // composer. Keep it first and make the separate draft recallable.
            if message.is_none() && !target.is_empty() {
                target
                    .history
                    .record_local_submission(self.editor.draft_message());
                return None;
            }
            let draft = self.editor.take_draft(TextArea::new());
            target.put_draft(draft);
            target.register = self.editor.register;
            if target.vim.enabled() && self.editor.vim.enabled() {
                target.vim = self.editor.vim;
            }
            target.edits = self.editor.edits;
            target.large_paste_counters = self.editor.large_paste_counters;
            target.paste_burst = self.editor.paste_burst;
            target.sync_popups();
        }
        message
    }
}

#[cfg(test)]
mod tests;
