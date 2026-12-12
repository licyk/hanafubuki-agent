// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! The draft while a search's match shows in its place (Codex's
//! `history_search_draft.rs`): its text area (text, cursor, placeholders)
//! and the pastes and images they stand for, put aside whole and put back
//! on Esc. A message given back to the composer meanwhile (a turn
//! interrupted with messages waiting) goes into the draft put aside, so Esc
//! never loses it; taking the match drops the draft, as in Codex.

use super::super::paste_input::PasteTarget;
use super::ChatComposer;
use crate::bottom_pane::textarea::TextArea;
use crate::user_message::UserMessage;

impl ChatComposer {
    /// Shows `entry` in the draft's place, with its images, what matched
    /// `query` highlighted; the draft is put aside unless it already is.
    pub(super) fn show_match(&mut self, entry: &UserMessage, query: &str) {
        let shown = self.take_draft(TextArea::new());
        if let Some(search) = self.history_search.as_mut() {
            search.saved.get_or_insert(shown);
        }
        self.replace_message(entry.clone());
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
            self.flush_pending_paste();
        }
        self.edit_draft(|composer| {
            if composer.input_kind() != super::super::InputKind::Message {
                composer.make_literal();
            }
            composer.textarea.set_cursor(composer.textarea.text().len());
            if !composer.textarea.is_empty() {
                composer.textarea.insert_str("\n\n");
            }
            composer.insert_paste(drafts.to_owned(), PasteTarget::Literal);
            composer.sync_popups();
        });
    }

    /// Runs `edit` on the draft, whether it shows or is put aside behind a
    /// match.
    pub(in crate::bottom_pane::chat_composer) fn edit_draft(
        &mut self,
        edit: impl FnOnce(&mut Self),
    ) {
        self.finish_insert();
        let Some(saved) = self
            .history_search
            .as_mut()
            .and_then(|search| search.saved.take())
        else {
            return self.direct_edit(edit);
        };
        let preview = self.swap_draft(saved);
        self.direct_edit(edit);
        let saved = self.swap_draft(preview);
        if let Some(search) = self.history_search.as_mut() {
            search.saved = Some(saved);
        }
    }
}
