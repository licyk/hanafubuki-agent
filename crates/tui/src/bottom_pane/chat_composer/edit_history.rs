// Modified from OpenAI Codex e03a040551 (Apache-2.0).

use super::{draft::SavedDraft, ChatComposer};
use crate::keymap::{self, Action};
use ratatui::crossterm::event::{KeyCode, KeyEvent};
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

// The same retention bounds as Codex. They constrain only snapshots, not input.
const MAX_UNDO_STEPS: usize = 64;
const MAX_UNDO_BYTES: usize = 8 * 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Edit {
    Typing,
    Backspace,
    Separate,
    Vim,
}

struct Group {
    kind: Edit,
    first: Instant,
    last: Instant,
    cursor: usize,
}

#[derive(Default)]
pub(super) struct EditHistory {
    undo: VecDeque<SavedDraft>,
    redo: VecDeque<SavedDraft>,
    group: Option<Group>,
    recording: bool,
}

impl EditHistory {
    fn trim(&mut self) {
        let mut bytes = self
            .undo
            .iter()
            .chain(&self.redo)
            .map(SavedDraft::bytes)
            .sum::<usize>();
        while self.undo.len() + self.redo.len() > MAX_UNDO_STEPS || bytes > MAX_UNDO_BYTES {
            let Some(old) = self.undo.pop_front().or_else(|| self.redo.pop_front()) else {
                break;
            };
            bytes -= old.bytes();
        }
    }

    pub(super) fn last_matches(&self, composer: &ChatComposer) -> bool {
        self.group.as_ref().is_some_and(|g| g.kind == Edit::Typing)
            && self
                .undo
                .back()
                .is_some_and(|before| composer.unchanged(before))
    }

    pub(super) fn discard_last(&mut self) {
        self.undo.pop_back();
        self.separate();
    }

    pub(super) fn separate(&mut self) {
        self.group = None;
    }
}

impl ChatComposer {
    pub(super) fn remember_edit(&mut self, previous: SavedDraft) {
        if !self.unchanged(&previous) {
            self.edits.separate();
            self.edits.redo.clear();
            self.edits.undo.push_back(previous);
            self.edits.trim();
        }
    }

    pub(super) fn step_edit(&mut self, redo: bool) {
        self.finish_insert();
        let from = if redo {
            &mut self.edits.redo
        } else {
            &mut self.edits.undo
        };
        let Some(previous) = from.pop_back() else {
            return;
        };
        let current = self.swap_draft(previous);
        let to = if redo {
            &mut self.edits.undo
        } else {
            &mut self.edits.redo
        };
        to.push_back(current);
        self.edits.trim();
        self.dismissed_command = None;
        self.history.reset_navigation();
        self.sync_popups();
    }

    pub(super) fn handle_edit_history_key(&mut self, key: KeyEvent) -> bool {
        if self.history_search_active() {
            return false;
        }
        let redo = keymap::matches(Action::Redo, &key);
        if !redo && !keymap::matches(Action::Undo, &key) {
            return false;
        }
        self.step_edit(redo);
        true
    }

    pub(super) fn direct_edit<R>(&mut self, apply: impl FnOnce(&mut Self) -> R) -> R {
        self.edit(Edit::Separate, Instant::now(), apply)
    }

    pub(super) fn edit<R>(
        &mut self,
        kind: Edit,
        at: Instant,
        apply: impl FnOnce(&mut Self) -> R,
    ) -> R {
        if self.edits.recording {
            return apply(self);
        }
        let kind = if self.vim.enabled() { Edit::Vim } else { kind };
        let group = self.edits.group.take().filter(|previous| {
            if kind == Edit::Vim {
                return previous.kind == kind;
            }
            previous.kind == kind
                && previous.cursor == self.textarea.cursor()
                && at.saturating_duration_since(previous.last) < Duration::from_millis(500)
                && (kind == Edit::Backspace
                    || at.saturating_duration_since(previous.first) < Duration::from_secs(1))
        });
        let first = group.as_ref().map_or(at, |g| g.first);
        let snapshot = if group.is_none() {
            self.snapshot(MAX_UNDO_BYTES)
        } else {
            None
        };
        self.edits.recording = true;
        let result = apply(self);
        // A successful submit ends the draft, including a submit via a popup.
        if !self.edits.recording {
            return result;
        }
        self.edits.recording = false;
        if let Some(before) = snapshot {
            if self.unchanged(&before) {
                return result;
            }
            self.remember_edit(before);
        } else if group.is_none() {
            self.edits = EditHistory::default();
            return result;
        }
        if kind != Edit::Separate {
            self.edits.group = Some(Group {
                kind,
                first,
                last: at,
                cursor: self.textarea.cursor(),
            });
        }
        result
    }

    pub(super) fn edit_key(&mut self, key: KeyEvent, now: Instant) {
        if self.vim.enabled() {
            return self.edit(Edit::Vim, now, |composer| {
                composer.input_keeping_elements(key)
            });
        }
        let pressed = |action| keymap::matches(action, &key);
        let kind = if pressed(Action::DeleteBackward) {
            Edit::Backspace
        } else if matches!(key.code,KeyCode::Char(c) if !c.is_control() && !crate::key_hint::has_ctrl_or_alt(key.modifiers))
        {
            Edit::Typing
        } else if [
            Action::DeleteForward,
            Action::DeleteBackwardWord,
            Action::DeleteForwardWord,
            Action::KillLine,
            Action::KillLineEnd,
            Action::KillLineStart,
            Action::Yank,
            Action::InsertNewline,
        ]
        .into_iter()
        .any(pressed)
        {
            Edit::Separate
        } else {
            self.edits.separate();
            self.input_keeping_elements(key);
            return;
        };
        let kind = if self.textarea.selected().is_some() {
            Edit::Separate
        } else {
            kind
        };
        self.edit(kind, now, |composer| composer.input_keeping_elements(key));
    }
}

#[cfg(test)]
mod tests;
