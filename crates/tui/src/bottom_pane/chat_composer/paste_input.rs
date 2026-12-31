// Modified from OpenAI Codex e03a040551 (Apache-2.0).

use std::time::Instant;

use super::{ChatComposer, InputKind, InputResult, KeyRedraw, Prefix, LARGE_PASTE_CHAR_THRESHOLD};
use crate::bottom_pane::paste_burst::{CharDecision, FlushResult};
use crate::keymap::editor_char;
use ratatui::crossterm::event::{KeyCode, KeyEvent};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum PasteTarget {
    Cursor,
    // A clipboard read reserves a range before later key presses can
    // change the active query, selection or Vim replacement mode.
    Reserved,
    Literal,
}

pub(super) fn normalize_paste(pasted: &str) -> String {
    pasted.replace("\r\n", "\n").replace('\r', "\n")
}

impl ChatComposer {
    pub(super) fn insert_paste(&mut self, pasted: String, target: PasteTarget) {
        let char_count = pasted.chars().count();
        if char_count > LARGE_PASTE_CHAR_THRESHOLD {
            self.finish_insert();
            let placeholder = self.next_large_paste_placeholder(char_count);
            self.textarea.insert_element(&placeholder);
            self.pending_pastes.push((placeholder, pasted));
        } else if target == PasteTarget::Literal
            || char_count <= 1
            || !self.paste_image_path(&pasted)
        {
            if target == PasteTarget::Cursor && self.vim.enabled() && !self.vim.normal() {
                self.vim_paste_text(&pasted);
            } else if target != PasteTarget::Literal {
                self.insert_visible(&pasted);
            } else {
                self.textarea.insert_str(&pasted);
            }
        }
    }

    pub(crate) fn set_disable_paste_burst(&mut self, disabled: bool) {
        if disabled != self.disable_paste_burst {
            self.flush_pending_paste();
            self.disable_paste_burst = disabled;
        }
    }

    /// A keystroke can change focus before it reaches the editor. Settle
    /// pending text against the event's timestamp before any dispatch.
    pub(crate) fn prepare_key(&mut self, key: KeyEvent, at: Instant) {
        if self.disable_paste_burst {
            return;
        }
        self.handle_paste_burst_flush(at);
        if editor_char(&key).is_none()
            && !(key.modifiers.is_empty() && matches!(key.code, KeyCode::Enter | KeyCode::Tab))
        {
            self.flush_pending_paste();
        }
    }

    pub fn handle_paste(&mut self, pasted: String) -> bool {
        self.clear_composer_prediction();
        self.textarea.terminal_paste();
        self.flush_pending_paste();
        self.apply_paste(pasted);
        true
    }

    pub(crate) fn flush_pending_paste(&mut self) {
        let first = self.paste_burst.pending_char();
        if let Some(pasted) = self.paste_burst.flush_before_modified_input() {
            if let Some(ch) = first.filter(|ch| pasted.len() == ch.len_utf8()) {
                self.insert_typed(ch, Instant::now());
            } else {
                self.apply_paste(pasted);
            }
        }
        self.paste_burst.clear_after_explicit_paste();
    }

    fn apply_paste(&mut self, pasted: String) {
        let pasted = normalize_paste(&pasted);
        if self.paste_into_history_search(&pasted) {
            return;
        }
        if let Some(input) = self.vim.search.input.as_mut() {
            input.insert_str(&pasted);
            self.update_vim_matches();
            return;
        }
        self.direct_edit(|c| c.insert_pasted_text(pasted, PasteTarget::Cursor));
    }

    pub(super) fn insert_pasted_text(&mut self, mut pasted: String, target: PasteTarget) {
        self.history.cancel_pending_navigation();
        if target == PasteTarget::Reserved {
            self.finish_insert();
        }
        self.replace_selection();
        if self.prefix == Prefix::Inline {
            let text = crate::text_formatting::strip_terminal_controls(&pasted);
            if target == PasteTarget::Cursor && self.vim.enabled() && !self.vim.normal() {
                self.vim_paste_text(&text);
            } else {
                self.textarea.insert_str(&text);
            }
            return;
        }
        self.skill_completion_space = None;
        let line = self.textarea.text()[..self.textarea.cursor()]
            .rsplit('\n')
            .next()
            .unwrap_or_default();
        let quote = self.prefix != Prefix::Shell
            && self.input_kind() == InputKind::Message
            && line.starts_with("> ")
            && pasted.contains('\n')
            && pasted.contains(|ch: char| !matches!(ch, '\n' | '\t'));
        if quote {
            pasted = pasted
                .strip_suffix('\n')
                .unwrap_or(&pasted)
                .replace('\n', "\n> ");
        }
        self.insert_paste(pasted, target);
        if quote {
            self.textarea.insert_str("\n\n");
        }
        self.sync_popups();
    }

    /// Plain separators within a burst belong to the pasted text, even
    /// when the already visible prefix has opened a completion popup.
    pub(super) fn capture_separator(&mut self, key: KeyEvent, now: Instant) -> bool {
        if self.disable_paste_burst || !key.modifiers.is_empty() || self.history_search_active() {
            return false;
        }
        let burst = &mut self.paste_burst;
        let recent = burst.recent_plain_char_count(now);
        let ch = match key.code {
            KeyCode::Tab if burst.is_active() || recent > 0 => '\t',
            KeyCode::Enter
                if burst.is_active()
                    || recent >= 2
                    || (self.input_kind() != InputKind::Command
                        && self
                            .paste_burst
                            .newline_should_insert_instead_of_submit(now)) =>
            {
                '\n'
            }
            _ => return false,
        };
        self.paste_burst.append_separator(ch, now);
        true
    }

    pub(crate) fn handle_paste_burst_flush(&mut self, now: Instant) -> bool {
        match self.paste_burst.flush_if_due(now) {
            FlushResult::Paste(pasted) => self.apply_paste(pasted),
            FlushResult::Typed(ch) => self.insert_typed(ch, now),
            FlushResult::None => return false,
        }
        true
    }

    fn insert_typed(&mut self, ch: char, now: Instant) {
        self.edit(
            if self.textarea.selected().is_some() {
                super::edit_history::Edit::Separate
            } else {
                super::edit_history::Edit::Typing
            },
            self.paste_burst.last_typed_at().unwrap_or(now),
            |c| {
                c.replace_selection();
                c.consume_completion_space(ch);
                c.insert_visible(&ch.to_string());
                c.sync_popups();
            },
        );
    }

    pub(super) fn handle_input_basic_with_time(
        &mut self,
        key: KeyEvent,
        now: Instant,
    ) -> (InputResult, KeyRedraw) {
        let preview_before = self.typing_preview().is_some();
        if let Some(ch) = editor_char(&key) {
            if !self.vim.enabled() && !self.disable_paste_burst {
                let decision = if ch.is_ascii() || self.completion_punctuation(ch) {
                    Some(self.paste_burst.on_plain_char(ch, now))
                } else {
                    // Short IME commits must be visible immediately.
                    if self.paste_burst.try_append_char_if_active(ch, now) {
                        return (InputResult::None, KeyRedraw::new(false, true));
                    }
                    if self.paste_burst.is_active() {
                        self.flush_pending_paste();
                    }
                    self.paste_burst.on_plain_char_no_hold(now)
                };
                let retains_first = matches!(decision, Some(CharDecision::RetainFirstChar));
                if self.buffer_char(decision, ch, now) {
                    // Retaining the first char reveals it through the typing
                    // preview; buffering keeps the previous frame steady.
                    let repaint =
                        retains_first && preview_before != self.typing_preview().is_some();
                    return (InputResult::None, KeyRedraw::new(repaint, true));
                }
            }
        }
        self.edit_key(key, now);
        (
            InputResult::None,
            KeyRedraw::new(true, self.is_in_paste_burst()),
        )
    }

    fn buffer_char(&mut self, decision: Option<CharDecision>, ch: char, now: Instant) -> bool {
        match decision {
            None => return false,
            Some(CharDecision::RetainFirstChar) => return true,
            Some(CharDecision::BeginBuffer { retro_chars }) => {
                let end = self.textarea.cursor();
                let before = &self.textarea.text()[..end];
                let Some(grab) =
                    self.paste_burst
                        .decide_begin_buffer(now, before, retro_chars as usize)
                else {
                    return false;
                };
                if !grab.grabbed.is_empty() {
                    self.textarea.replace_range(grab.start_byte..end, "");
                    // The tentative IME prefix is part of this paste, not a
                    // second undo stop on an identical draft.
                    if self.edits.last_matches(self) {
                        self.edits.discard_last();
                    }
                }
            }
            Some(CharDecision::BufferAppend | CharDecision::BeginBufferFromPending) => {}
        }
        self.paste_burst.append_char_to_buffer(ch, now);
        true
    }
}

#[cfg(test)]
mod tests;
