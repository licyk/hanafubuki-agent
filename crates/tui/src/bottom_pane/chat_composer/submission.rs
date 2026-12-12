// Modified from OpenAI Codex e03a040551 (Apache-2.0).

use super::{ChatComposer, InputKind, InputResult, UserMessage};
use std::time::Instant;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) enum Prefix {
    #[default]
    Normal,
    Shell,
    LiteralSlash,
}

impl ChatComposer {
    pub(super) fn insert_visible(&mut self, text: &str) {
        let at_start = self.textarea.cursor() == 0;
        self.textarea.insert_str(text);
        if at_start && !text.is_empty() {
            self.absorb_prefix();
        }
    }

    // Only a new insertion at the start can grant shell intent. Deleting
    // a character or expanding a placeholder must never enter this mode.
    pub(super) fn absorb_prefix(&mut self) {
        if self.prefix == Prefix::Shell {
            return;
        }
        if self.textarea.text().starts_with('!') {
            self.textarea.replace_range(0..1, "");
            self.prefix = Prefix::Shell;
        } else {
            self.prefix = Prefix::Normal;
        }
    }

    pub(super) fn make_literal(&mut self) {
        if self.prefix == Prefix::Shell {
            self.textarea.insert_str_at(0, "!");
        }
        self.prefix = Prefix::LiteralSlash;
    }

    pub(super) fn input_kind(&self) -> InputKind {
        match self.prefix {
            Prefix::Shell => InputKind::Shell,
            Prefix::Normal if self.textarea.text().starts_with('/') => InputKind::Command,
            _ => InputKind::Message,
        }
    }

    pub(super) fn prepare_submission(&mut self) -> Option<UserMessage> {
        self.take_input(false)
    }

    fn take_input(&mut self, queue: bool) -> Option<UserMessage> {
        let kind = self.input_kind();
        if !queue && kind == InputKind::Command && self.reject_unrecognized_command() {
            return None;
        }
        let text = self.current_text_with_pending().trim().to_owned();
        if text.is_empty() && self.images.is_empty() {
            return None;
        }
        let message = UserMessage {
            text,
            kind: if !queue && kind == InputKind::Command {
                InputKind::Message
            } else {
                kind
            },
            images: std::mem::take(&mut self.images),
        };
        self.prefix = Prefix::Normal;
        self.textarea.set_text_clearing_elements("");
        self.pending_pastes.clear();
        self.history.record_local_submission(UserMessage {
            kind,
            ..message.clone()
        });
        Some(message)
    }

    pub(super) fn submit_key(&mut self, tab: bool, now: Instant) -> (InputResult, bool) {
        self.handle_paste_burst_flush(now);
        if self.input_kind() != InputKind::Command
            && self
                .paste_burst
                .newline_should_insert_instead_of_submit(now)
        {
            if tab {
                if !self.paste_burst.try_append_char_if_active('\t', now) {
                    self.textarea.insert_str("\t");
                    self.paste_burst.extend_window(now);
                }
            } else if !self.paste_burst.append_newline_if_active(now) {
                self.textarea.insert_str("\n");
                self.paste_burst.extend_window(now);
            }
            return (InputResult::None, true);
        }
        if let Some(text) = self.paste_burst.flush_before_modified_input() {
            self.handle_paste(text);
        }
        let busy = self.is_task_running || self.is_compacting;
        if tab && !busy && self.prefix == Prefix::Shell {
            return (InputResult::None, true);
        }
        let queue = busy && tab;
        if !queue && self.input_kind() == InputKind::Command {
            if let Some(result) = self.try_dispatch_slash_command() {
                return (result, true);
            }
        }
        let result = match self.take_input(queue) {
            Some(message)
                if queue
                    || (busy
                        && message.kind == InputKind::Message
                        && message.text.starts_with('!')) =>
            {
                InputResult::Queued(message)
            }
            Some(message) => InputResult::Submitted(message),
            None => InputResult::None,
        };
        (result, true)
    }
}
