// Modified from OpenAI Codex e03a040551 (Apache-2.0).

use super::{ChatComposer, InputKind, InputResult};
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

    fn take_input(&mut self, queue: bool, busy: bool) -> InputResult {
        use crate::commands::{parse_input, ParsedInput};
        let mut message = self.expanded_message();
        let start = message.text.len() - message.text.trim_start().len();
        let end = message.text.trim_end().len().max(start);
        if start == end && self.images.is_empty() {
            return InputResult::None;
        }
        message.keep_text(start..end);
        let mut dispatch = None;
        if message.kind == InputKind::Command {
            match parse_input(&message.text) {
                ParsedInput::Message
                    if message.command.as_ref().is_some_and(|c| !c.is_current()) =>
                {
                    self.report_slash_error("The selected command is no longer available.".into());
                    return InputResult::None;
                }
                ParsedInput::Message => {
                    message.kind = InputKind::Message;
                    message.command = None;
                }
                ParsedInput::Command(choice, args) => {
                    if !queue {
                        if let Some(reason) = self.command_refusal(&choice, &args) {
                            self.report_slash_error(reason);
                            return InputResult::None;
                        }
                        dispatch = Some((choice.clone(), args));
                    }
                    message.command.get_or_insert(choice);
                }
                ParsedInput::Unrecognized(name) if !queue => {
                    self.reject_unrecognized_command(name);
                    return InputResult::None;
                }
                ParsedInput::Unrecognized(_) => {}
            }
        }
        message.images = std::mem::take(&mut self.images);
        self.command = None;
        self.prefix = Prefix::Normal;
        self.textarea.set_text_clearing_elements("");
        self.pending_pastes.clear();
        if !queue
            || message.kind != InputKind::Command
            || message.command.as_ref().is_some_and(|command| {
                self.command_allowed(&command.name)
                    && command.is_current()
                    && (message.images.is_empty() || command.accepts_images())
            })
        {
            self.history.record_local_submission(message.clone());
        }
        if let Some((command, args)) = dispatch {
            InputResult::Command(command, message.into_arguments(&args))
        } else if queue
            || (busy && message.kind == InputKind::Message && message.text.starts_with('!'))
        {
            InputResult::Queued(message)
        } else {
            InputResult::Submitted(message)
        }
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
        (self.take_input(busy && tab, busy), true)
    }
}
