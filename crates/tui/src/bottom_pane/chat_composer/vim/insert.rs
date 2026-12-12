// Modified from OpenAI Codex e03a040551 (Apache-2.0).

//! Record resolved editor actions for dot. A later keymap or new yank
//! cannot change what was inserted by an earlier change.

use super::super::register::Register;
use super::{ChatComposer, Command, Prefix};
use crate::bottom_pane::textarea::TextArea;
use crate::keymap::Action;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::sync::Arc;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone)]
pub(super) struct Change {
    command: Command,
    count: usize,
    steps: Vec<Step>,
    modified: bool,
}

#[derive(Clone)]
enum Step {
    Text(String),
    Key(Action, bool),
    Yank(Arc<Register>),
}

impl Change {
    pub(super) fn new(command: Command, count: usize) -> Self {
        let modified = !matches!(command,Command::Insert(action) if !matches!(action,Action::VimOpenLineAbove|Action::VimOpenLineBelow));
        Self {
            command,
            count,
            steps: Vec::new(),
            modified,
        }
    }
}

#[derive(Default)]
pub(super) struct Insertion {
    pub(super) change: Option<Change>,
    replaced: Vec<Replacement>,
}

struct Replacement {
    previous: usize,
    start: usize,
    end: usize,
    original: String,
    prefix: Prefix,
}

impl ChatComposer {
    pub(in crate::bottom_pane::chat_composer) fn finish_insert(&mut self) {
        let insertion = std::mem::take(&mut self.vim.insert);
        if let Some(change) = insertion.change.filter(|c| c.modified) {
            self.vim.last = Some(change);
        }
        self.edits.separate();
    }

    pub(super) fn repeat_vim(&mut self) {
        let Some(change) = self.vim.last.take() else {
            return;
        };
        let count = self.vim.counts.take();
        self.edits.separate();
        self.direct_edit(|c| {
            for _ in 0..count {
                if !c.apply_vim(&change.command, change.count) {
                    break;
                }
                for step in &change.steps {
                    c.replay_step(step);
                }
                if !c.vim.normal() {
                    c.leave_insert();
                }
            }
        });
        self.vim.last = Some(change);
    }

    pub(in crate::bottom_pane::chat_composer) fn input_vim(&mut self, key: KeyEvent) {
        if self.edit_selection(key) {
            self.vim.insert.replaced.clear();
            return;
        }
        match TextArea::editor_action(&key) {
            Some(Action::Yank) => {
                if let Some(register) = self.register.clone() {
                    self.insert_step(Step::Yank(register));
                }
            }
            Some(action) => self.insert_step(Step::Key(
                action,
                key.modifiers == KeyModifiers::CONTROL
                    && matches!(key.code, KeyCode::Char('a' | 'e')),
            )),
            None => {
                if let KeyCode::Char(ch) = key.code {
                    if !ch.is_control() && !crate::key_hint::has_ctrl_or_alt(key.modifiers) {
                        self.consume_completion_space(ch);
                        self.insert_step(Step::Text(ch.to_string()));
                    }
                }
            }
        }
        self.skill_completion_space = None;
    }

    pub(in crate::bottom_pane::chat_composer) fn vim_paste_text(&mut self, text: &str) {
        self.insert_step(Step::Text(text.to_owned()));
    }

    fn insert_step(&mut self, step: Step) {
        let at = self.textarea.cursor();
        let before = (self.textarea.text().len(), self.prefix);
        self.replay_step(&step);
        let modified =
            before != (self.textarea.text().len(), self.prefix) || matches!(step, Step::Text(_));
        if !modified && at == self.textarea.cursor() {
            return;
        }
        let change = self
            .vim
            .insert
            .change
            .get_or_insert_with(|| Change::new(Command::Insert(Action::VimEnterInsert), 1));
        change.modified |= modified;
        if let (Some(Step::Text(prev)), Step::Text(next)) = (change.steps.last_mut(), &step) {
            prev.push_str(next);
        } else {
            change.steps.push(step);
        }
    }

    fn replay_step(&mut self, step: &Step) {
        match step {
            Step::Text(text) if self.vim.replacing() => self.replace_vim_text(text),
            Step::Text(text) => self.insert_visible(text),
            Step::Yank(register) => {
                self.vim.insert.replaced.clear();
                self.put_register(register, 1, None);
            }
            Step::Key(action, cross_line) => {
                if *action == Action::DeleteBackward {
                    if self.vim.replacing() && self.restore_replacement() {
                        return;
                    }
                    if self.prefix == Prefix::Shell && self.textarea.cursor() == 0 {
                        self.prefix = Prefix::Normal;
                        return;
                    }
                }
                self.vim.insert.replaced.clear();
                let elements = (!self.pending_pastes.is_empty() || !self.images.is_empty())
                    .then(|| self.textarea.element_payloads());
                self.textarea.apply_editor_action(*action, *cross_line);
                if let Some(fragment) = self.textarea.take_cut() {
                    self.remember_fragment(fragment);
                }
                if let Some(elements) = elements {
                    self.reconcile_deleted_elements(elements);
                }
            }
        }
    }

    fn replace_vim_text(&mut self, text: &str) {
        for grapheme in text.graphemes(true) {
            let t = &mut self.textarea;
            let previous = t.cursor();
            while t.cursor() < t.text().len() && !t.is_vim_command_target(t.cursor()) {
                t.set_cursor(t.next_atomic_boundary(t.cursor()));
            }
            let start = t.cursor();
            let end = if grapheme == "\n" || start == t.end_of_current_line() {
                start
            } else {
                t.next_atomic_boundary(start)
            };
            let original = t.text()[start..end].to_owned();
            let prefix = self.prefix;
            t.replace_range(start..end, grapheme);
            if start == 0 {
                self.absorb_prefix();
            }
            self.vim.insert.replaced.push(Replacement {
                previous,
                start,
                end: self.textarea.cursor(),
                original,
                prefix,
            });
        }
    }

    fn restore_replacement(&mut self) -> bool {
        let Some(step) = self
            .vim
            .insert
            .replaced
            .pop()
            .filter(|s| s.end == self.textarea.cursor())
        else {
            return false;
        };
        self.textarea
            .replace_range(step.start..step.end, &step.original);
        self.textarea.set_cursor(step.previous);
        self.prefix = step.prefix;
        true
    }
}
