// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! The draft's images (Codex's `chat_composer/attachment_state.rs`): each
//! an atomic `[Image #N]` element of the text, numbered in the order of
//! `images`. Ctrl+V (`composer.paste_image`) asks the app for the
//! clipboard's image while the composer has the keys and no popup or
//! history search is open; a paste that names one image file attaches the
//! file. Deleting a placeholder drops its image, and a clipboard image's
//! copy with it, and renumbers the rest. A message sent, recalled or put
//! back brings its images; one whose clipboard copy is gone comes back
//! without it (`UserMessage::available`). Codex's remote image rows are not
//! ported.

use hanafubuki_agent_session_types::MAXIMUM_USER_IMAGES_PER_MESSAGE;
use ratatui::crossterm::event::{KeyEvent, KeyEventKind};

use super::ChatComposer;
use crate::app_event::AppEvent;
use crate::clipboard::image_file::{self, file_image, Inspection};
use crate::clipboard::paste::normalize_pasted_path;
use crate::history_cell;
use crate::key_hint::is_altgr;
use crate::keymap::{self, Action};
use crate::user_message::{image_label, label_ranges, MessageImage, UserMessage};

impl ChatComposer {
    /// Takes Ctrl+V's key, whether or not it asks for the clipboard now.
    pub(super) fn handle_paste_image_key(&mut self, key: &KeyEvent) -> bool {
        // On Windows Ctrl+Alt is AltGr, which types a character (`@` is
        // AltGr+V on a Hungarian keyboard).
        if key.kind != KeyEventKind::Press
            || is_altgr(key.modifiers)
            || !keymap::matches(Action::PasteImage, key)
        {
            return false;
        }
        self.flush_pending_paste();
        if self.takes_images() {
            self.app_event_tx.send(AppEvent::PasteImage);
        }
        true
    }

    /// Whether the clipboard's image goes into this draft: the composer has
    /// the keys, with no popup or history search open.
    pub(crate) fn takes_images(&self) -> bool {
        self.has_focus && !self.popup_active()
    }

    /// Why no image can be attached to the draft now; `Ok` when one can.
    pub(crate) fn image_attachable(&self) -> Result<(), String> {
        if self.images.len() >= MAXIMUM_USER_IMAGES_PER_MESSAGE {
            return Err(format!(
                "A message carries at most {MAXIMUM_USER_IMAGES_PER_MESSAGE} images; remove one \
                 first."
            ));
        }
        if self.prefix == super::Prefix::Shell {
            return Err("A `!` command takes no images.".to_string());
        }
        Ok(())
    }

    /// Attaches `image` at the cursor as the next `[Image #N]`.
    pub(crate) fn attach_image(&mut self, image: MessageImage) {
        self.direct_edit(|c| c.insert_image(image));
    }

    fn insert_image(&mut self, image: MessageImage) {
        self.replace_selection();
        self.textarea
            .insert_element(&image_label(self.images.len() + 1));
        self.images.push(image);
        self.sync_popups();
    }

    /// A paste that names one image file attaches the file, followed by a
    /// space (Codex); `false` when it names none, and it is text. An image
    /// that cannot be attached is said why, and pasted as text.
    pub(super) fn paste_image_path(&mut self, pasted: &str) -> bool {
        // A `!` command's argument is its own.
        if self.prefix == super::Prefix::Shell {
            return false;
        }
        let Some(path) = normalize_pasted_path(pasted, self.wsl) else {
            return false;
        };
        let refusal = match image_file::inspect(&path) {
            Inspection::NotAnImage => return false,
            Inspection::Refused(why) => why,
            Inspection::Image => match self.image_attachable() {
                Ok(()) => {
                    self.attach_image(file_image(&path));
                    self.textarea.insert_str(" ");
                    return true;
                }
                Err(why) => why,
            },
        };
        self.app_event_tx.send(AppEvent::InsertHistoryCell(Box::new(
            history_cell::new_error_event(refusal),
        )));
        false
    }

    /// Drops the images whose placeholders were deleted, each a removed
    /// element's text, and renumbers the rest.
    pub(super) fn drop_deleted_images(&mut self, removed: &[String]) {
        let mut kept = Vec::with_capacity(self.images.len());
        for (index, image) in std::mem::take(&mut self.images).into_iter().enumerate() {
            if !removed.contains(&image_label(index + 1)) {
                kept.push((index + 1, image));
            }
        }
        // Each number only falls, onto one freed before it.
        for (index, (number, _)) in kept.iter().enumerate() {
            if *number != index + 1 {
                self.textarea
                    .replace_element_payload(&image_label(*number), &image_label(index + 1));
            }
        }
        self.images = kept.into_iter().map(|(_, image)| image).collect();
    }

    /// The draft as a message: its text with the large pastes put back,
    /// and its images.
    pub(super) fn draft_message(&self) -> UserMessage {
        UserMessage {
            images: self.images.clone(),
            ..self.expanded_message()
        }
    }

    pub(super) fn expanded_message(&self) -> UserMessage {
        let (text, pastes) = self.textarea.expanded_text(&self.pending_pastes);
        let mut message = UserMessage {
            text,
            pastes,
            kind: self.input_kind(),
            command: self.command.clone(),
            images: Vec::new(),
        };
        if message.kind == super::InputKind::Shell {
            message.prepend("!");
        }
        message
    }

    /// Replaces the draft with `message`, its images attached, with the
    /// cursor at the end. The draft's own images are let go, not removed:
    /// the history may hold them.
    pub(crate) fn set_message(&mut self, message: UserMessage) {
        self.direct_edit(|c| c.replace_message(message));
    }

    pub(super) fn replace_message(&mut self, message: UserMessage) {
        self.history.cancel_pending_navigation();
        self.textarea.replace_draft("");
        self.pending_pastes.clear();
        self.images.clear();
        self.prefix = super::Prefix::Normal;
        self.dismissed_command = None;
        self.skill_completion_space = None;
        self.command = message.command.clone();
        self.prepend_message(message);
        self.textarea.set_cursor(self.textarea.text().len());
        self.sync_popups();
    }

    /// Puts `message` before the draft, on lines of its own; its images
    /// come first, the draft's renumbered after them.
    pub(super) fn prepend_message(&mut self, message: UserMessage) {
        let mut message = message.available();
        if !self.is_empty() {
            self.make_literal();
        } else if message.kind == super::InputKind::Shell {
            message.keep_text(1..message.text.len());
            self.prefix = super::Prefix::Shell;
        } else if message.kind == super::InputKind::Message && message.text.starts_with('/') {
            self.prefix = super::Prefix::LiteralSlash;
        }
        let count = message.images.len();
        // Highest first: each new number is above every old one.
        for number in (1..=self.images.len()).rev() {
            self.textarea
                .replace_element_payload(&image_label(number), &image_label(number + count));
        }
        let mut text = String::new();
        let mut mentions = Vec::new();
        let mut pastes = Vec::new();
        let mut copied = 0;
        let end = message.text.len();
        for range in message.pastes.into_iter().chain(std::iter::once(end..end)) {
            let segment = &message.text[copied..range.start];
            if message.kind == super::InputKind::Shell {
                text.push_str(segment);
            } else {
                let (part, links) = crate::mention_codec::decode(segment);
                for mut link in links {
                    link.range = text.len() + link.range.start..text.len() + link.range.end;
                    mentions.push(link);
                }
                text.push_str(&part);
            }
            if !range.is_empty() {
                let paste = &message.text[range.clone()];
                let label = self.next_large_paste_placeholder(paste.chars().count());
                let start = text.len();
                text.push_str(&label);
                pastes.push(start..text.len());
                self.pending_pastes.push((label, paste.into()));
            }
            copied = range.end;
        }
        // An image its text does not name (sent by another host) still
        // shows.
        let named = label_ranges(&text, count);
        for number in (1..=count).filter(|number| !named.iter().any(|(_, n)| n == number)) {
            if !text.is_empty() {
                text.push(' ');
            }
            text.push_str(&image_label(number));
        }
        if !self.textarea.is_empty() {
            text.push('\n');
        }
        self.textarea.insert_str_at(0, &text);
        for (range, _) in label_ranges(&text, count) {
            self.textarea.mark_element(range);
        }
        for range in pastes {
            self.textarea.mark_element(range);
        }
        for mention in mentions {
            self.textarea.mark_link(mention.range, mention.path);
        }
        self.images.splice(0..0, message.images);
    }
}

#[cfg(test)]
mod tests;
