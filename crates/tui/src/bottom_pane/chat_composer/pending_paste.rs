// Modified from OpenAI Codex e03a040551 (Apache-2.0).

use super::paste_input::{normalize_paste, PasteTarget};
use super::{ChatComposer, InputKind, Prefix};
use crate::{
    app_event::AppEvent,
    clipboard::{
        paste::normalize_pasted_path,
        reading::{Job, Read, Source, Trigger},
    },
    commands::{parse_input, ParsedInput},
};
use std::ops::Range;

impl ChatComposer {
    pub(crate) fn paste_clipboard(&mut self, trigger: Trigger) {
        if !self.takes_images() || self.textarea.awaiting_clipboard() {
            return;
        }
        self.flush_pending_paste();
        self.direct_edit(|c| {
            let pos = c.textarea.cursor();
            let range = c.textarea.selected().unwrap_or(pos..pos);
            let slot = c.textarea.mark_paste(range, Some(trigger));
            c.app_event_tx.send(AppEvent::ReadPaste(Job {
                slot,
                source: Source::Clipboard {
                    quiet: trigger == Trigger::EmptyPaste,
                    refusal: c.image_attachable().err(),
                },
            }));
        });
    }

    pub(super) fn paste_image_path(&mut self, pasted: &str) -> bool {
        if self.prefix == Prefix::Shell || pasted.contains('\n') {
            return false;
        }
        let Some(path) = normalize_pasted_path(pasted, self.wsl) else {
            return false;
        };
        // An explicit path can also name an extensionless image.
        if image::ImageFormat::from_path(&path).is_err()
            && !(path
                .parent()
                .is_some_and(|p| !p.as_os_str().is_empty() && p.parent().is_some())
                || pasted.starts_with("file://")
                || pasted.starts_with("./"))
        {
            return false;
        }
        let start = self.textarea.cursor();
        self.insert_visible(pasted);
        // A path can arrive separately from "/cd ". An image probe would
        // consume the next Enter even though this command takes only text.
        if self.prefix == Prefix::Shell
            || (self.input_kind() == InputKind::Command
                && matches!(parse_input(self.textarea.text()), ParsedInput::Command(command, _) if !command.accepts_images()))
        {
            return true;
        }
        let slot = self
            .textarea
            .mark_paste(start..self.textarea.cursor(), None);
        self.app_event_tx.send(AppEvent::ReadPaste(Job {
            slot,
            source: Source::Path(path),
        }));
        true
    }

    pub(crate) fn paste_pending(&self) -> bool {
        self.textarea.has_pending_paste()
    }

    pub(crate) fn cancel_paste(&mut self) -> bool {
        self.textarea.cancel_paste()
    }

    pub(crate) fn finish_paste(&mut self) {
        self.apply_ready_pastes(true);
    }

    /// A restored snapshot can refer to a paste that completed while
    /// another draft was shown. Its original range follows only disjoint edits.
    pub(super) fn apply_ready_pastes(&mut self, announce: bool) {
        while let Some(pending) = self.textarea.ready_paste() {
            let Some(result) = pending.slot.result() else {
                continue;
            };
            match result {
                Ok(Read::Unchanged) => {}
                Ok(Read::Image(image)) => {
                    if let Err(why) = self.image_attachable() {
                        if announce {
                            self.report_slash_error(why);
                        }
                        continue;
                    }
                    self.insert_at_target(pending.range, |c| {
                        c.insert_image(image.clone());
                        if pending.trigger.is_none() {
                            c.textarea.insert_str(" ");
                        }
                    });
                }
                Ok(Read::Text(text)) => self.insert_at_target(pending.range, |c| {
                    c.insert_pasted_text(normalize_paste(text), PasteTarget::Reserved)
                }),
                Err(why) if announce => self.report_slash_error(why.clone()),
                Err(_) => {}
            }
        }
    }

    fn insert_at_target(&mut self, range: Range<usize>, apply: impl FnOnce(&mut Self)) {
        let cursor = self.textarea.cursor();
        let tail = self.textarea.text().len() - cursor;
        self.textarea.set_cursor(range.start);
        if !range.is_empty() {
            let elements = self.textarea.element_payloads();
            self.textarea.replace_range(range.clone(), "");
            self.reconcile_deleted_elements(elements);
        }
        apply(self);
        if cursor < range.start {
            self.textarea.set_cursor(cursor);
        } else if cursor > range.end {
            self.textarea
                .set_cursor(self.textarea.text().len().saturating_sub(tail));
        }
        self.sync_popups();
    }
}
