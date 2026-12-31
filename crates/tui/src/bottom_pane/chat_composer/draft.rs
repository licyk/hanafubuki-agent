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

use super::{edit_history::EditHistory, ChatComposerHistory};
use crate::agent_bridge::InputTarget;

#[derive(Default)]
pub(super) struct Sessions {
    current: Option<InputTarget>,
    parked: std::collections::HashMap<InputTarget, Parked>,
}

struct Parked {
    draft: SavedDraft,
    edits: EditHistory,
    history: ChatComposerHistory,
}

impl ChatComposer {
    // A newly created session owns the draft being edited on its welcome screen.
    pub(crate) fn bind_input_target(&mut self, target: InputTarget) {
        self.sessions.current = Some(target);
    }

    pub(crate) fn input_target(&self) -> Option<&InputTarget> {
        self.sessions.current.as_ref()
    }

    pub(crate) fn switch_input_target(&mut self, target: InputTarget) {
        let Some(old) = self.sessions.current.replace(target.clone()) else {
            return;
        };
        if old == target {
            return;
        }
        self.clear_composer_prediction();
        self.flush_pending_paste();
        self.cancel_history_search();
        self.finish_insert();
        self.vim.reset();
        self.textarea.set_highlights(Vec::new());
        self.history.leave_session();
        let parked = Parked {
            draft: self.take_draft(TextArea::new()),
            edits: std::mem::take(&mut self.edits),
            history: std::mem::replace(&mut self.history, ChatComposerHistory::new()),
        };
        self.sessions.parked.insert(old, parked);
        self.attachment_rows = Default::default();
        self.active_popup = super::ActivePopup::None;
        self.dismissed_command = None;
        self.dismissed_mention_token = None;
        self.textarea_state = Default::default();
        if let Some(parked) = self.sessions.parked.remove(&target) {
            self.history = parked.history;
            self.edits = parked.edits;
            self.edits.separate();
            self.put_draft(parked.draft);
        }
        self.sync_popups();
    }
}
