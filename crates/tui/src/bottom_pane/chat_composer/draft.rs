// Modified from OpenAI Codex e03a040551 (Apache-2.0).

use super::{ChatComposer, Prefix, TextArea};
use crate::commands::Choice;
use crate::user_message::MessageImage;
use std::sync::Arc;

/// The editable part of a composer. The clipboard, cut register, display
/// caches and pending terminal input do not rewind with the draft.
pub(super) struct SavedDraft {
    pub(super) textarea: TextArea,
    prefix: Prefix,
    command: Option<Arc<Choice>>,
    pending_pastes: Vec<(String, String)>,
    images: Vec<MessageImage>,
    completion_space: Option<usize>,
}

fn retained_bytes(
    textarea: &TextArea,
    pastes: &[(String, String)],
    images: &[MessageImage],
) -> usize {
    textarea.retained_bytes()
        + pastes
            .iter()
            .map(|(name, paste)| name.len() + paste.len())
            .sum::<usize>()
        + images
            .iter()
            .map(|image| {
                image.name.len()
                    + match &image.source {
                        crate::user_message::ImageSource::File(p)
                        | crate::user_message::ImageSource::Workspace(p) => p.as_os_str().len(),
                        _ => 0,
                    }
            })
            .sum::<usize>()
}

impl SavedDraft {
    pub(super) fn bytes(&self) -> usize {
        retained_bytes(&self.textarea, &self.pending_pastes, &self.images)
    }
}

impl ChatComposer {
    pub(super) fn snapshot(&self, budget: usize) -> Option<SavedDraft> {
        (retained_bytes(&self.textarea, &self.pending_pastes, &self.images) <= budget).then(|| {
            SavedDraft {
                textarea: self.textarea.snapshot(),
                prefix: self.prefix,
                command: self.command.clone(),
                pending_pastes: self.pending_pastes.clone(),
                images: self.images.clone(),
                completion_space: self.skill_completion_space,
            }
        })
    }

    pub(super) fn unchanged(&self, saved: &SavedDraft) -> bool {
        self.prefix == saved.prefix
            && self.textarea.same_content(&saved.textarea)
            && self.pending_pastes == saved.pending_pastes
            && self.images == saved.images
            && self.command == saved.command
    }

    pub(super) fn take_draft(&mut self, textarea: TextArea) -> SavedDraft {
        SavedDraft {
            textarea: std::mem::replace(&mut self.textarea, textarea),
            prefix: std::mem::take(&mut self.prefix),
            command: self.command.take(),
            pending_pastes: std::mem::take(&mut self.pending_pastes),
            images: std::mem::take(&mut self.images),
            completion_space: self.skill_completion_space.take(),
        }
    }

    pub(super) fn put_draft(&mut self, draft: SavedDraft) {
        self.attachment_rows = Default::default();
        self.prefix = draft.prefix;
        self.command = draft.command;
        self.textarea = draft.textarea;
        self.pending_pastes = draft.pending_pastes;
        self.images = draft.images;
        self.skill_completion_space = draft.completion_space;
        self.apply_ready_pastes(false);
    }

    pub(super) fn swap_draft(&mut self, draft: SavedDraft) -> SavedDraft {
        let current = self.take_draft(TextArea::new());
        self.put_draft(draft);
        current
    }
}
