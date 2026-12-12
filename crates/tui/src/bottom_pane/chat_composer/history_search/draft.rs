// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! The draft while a search's match shows in its place (Codex's
//! `history_search_draft.rs`): its text area (text, cursor, placeholders)
//! and the pastes and images they stand for, put aside whole and put back
//! on Esc. A message given back to the composer meanwhile (a turn
//! interrupted with messages waiting) goes into the draft put aside, so Esc
//! never loses it; taking the match drops the draft, as in Codex.

use super::ChatComposer;
use crate::bottom_pane::textarea::TextArea;
use crate::user_message::{MessageImage, UserMessage};

pub(in crate::bottom_pane::chat_composer) struct SavedDraft {
    pub(in crate::bottom_pane::chat_composer) textarea: TextArea,
    prefix: super::super::Prefix,
    command: Option<std::sync::Arc<crate::commands::Choice>>,
    pending_pastes: Vec<(String, String)>,
    images: Vec<MessageImage>,
}

impl ChatComposer {
    /// Shows `entry` in the draft's place, with its images, what matched
    /// `query` highlighted; the draft is put aside unless it already is.
    pub(super) fn show_match(&mut self, entry: &UserMessage, query: &str) {
        let shown = self.take_draft(TextArea::new());
        if let Some(search) = self.history_search.as_mut() {
            search.saved.get_or_insert(shown);
        }
        self.set_message(entry.clone());
        let highlights = super::match_ranges(self.textarea.text(), query);
        self.textarea.set_highlights(highlights);
    }

    /// The draft back in place of a match shown.
    pub(super) fn show_saved_draft(&mut self) {
        if let Some(saved) = self
            .history_search
            .as_mut()
            .and_then(|search| search.saved.take())
        {
            self.put_draft(saved);
        }
    }

    pub(crate) fn append_question_drafts(&mut self, drafts: &str) {
        if self.history_search.is_none() {
            if let Some(paste) = self.paste_burst.flush_before_modified_input() {
                self.handle_paste(paste);
            }
        }
        self.edit_draft(|composer| {
            if composer.input_kind() != super::super::InputKind::Message {
                composer.make_literal();
            }
            composer.textarea.set_cursor(composer.textarea.text().len());
            if !composer.textarea.is_empty() {
                composer.textarea.insert_str("\n\n");
            }
            composer.textarea.insert_str(drafts);
            composer.sync_popups();
        });
    }

    /// Runs `edit` on the draft, whether it shows or is put aside behind a
    /// match.
    pub(in crate::bottom_pane::chat_composer) fn edit_draft(
        &mut self,
        edit: impl FnOnce(&mut Self),
    ) {
        let Some(saved) = self
            .history_search
            .as_mut()
            .and_then(|search| search.saved.take())
        else {
            return edit(self);
        };
        let preview = self.take_draft(saved.textarea);
        self.prefix = saved.prefix;
        self.command = saved.command;
        self.pending_pastes = saved.pending_pastes;
        self.images = saved.images;
        edit(self);
        let saved = self.take_draft(preview.textarea);
        self.prefix = preview.prefix;
        self.command = preview.command;
        self.pending_pastes = preview.pending_pastes;
        self.images = preview.images;
        if let Some(search) = self.history_search.as_mut() {
            search.saved = Some(saved);
        }
    }

    /// The draft shown, `textarea` in its place, its pastes and images
    /// taken with it.
    pub(in crate::bottom_pane::chat_composer) fn take_draft(
        &mut self,
        textarea: TextArea,
    ) -> SavedDraft {
        SavedDraft {
            prefix: std::mem::take(&mut self.prefix),
            command: self.command.take(),
            textarea: std::mem::replace(&mut self.textarea, textarea),
            pending_pastes: std::mem::take(&mut self.pending_pastes),
            images: std::mem::take(&mut self.images),
        }
    }

    pub(in crate::bottom_pane::chat_composer) fn put_draft(&mut self, draft: SavedDraft) {
        self.prefix = draft.prefix;
        self.command = draft.command;
        self.textarea = draft.textarea;
        self.pending_pastes = draft.pending_pastes;
        self.images = draft.images;
    }
}
