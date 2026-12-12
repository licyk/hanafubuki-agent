// Modified from OpenAI Codex e03a040551 (Apache-2.0).

//! Modal keys belong to this draft, including the search minibuffer.
//! Text, images, the register and the undo stack are shared with ordinary editing.

mod commands;
mod insert;
mod operators;
mod search;

use super::{ActivePopup, ChatComposer, Prefix};
use crate::bottom_pane::textarea::{
    motions::{Find, Motion},
    objects::{Scope, TextObject},
};
use crate::keymap::{self, Action, Context};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::time::{Duration, Instant};

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Mode {
    #[default]
    Insert,
    Normal,
    Replace,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Operator {
    Delete,
    Change,
    Yank,
}

#[derive(Clone, Copy)]
enum Pending {
    Operator(Operator),
    Object(Operator, Scope),
    Find(Find, Option<Operator>),
    Replace,
}

#[derive(Clone)]
enum Target {
    Line,
    Character,
    Backward,
    Motion(Motion),
    Object(TextObject, Scope),
    Find(Find, char),
    Jump(bool),
    Search(search::Query),
}

#[derive(Clone)]
enum Command {
    Insert(Action),
    Replace(char),
    Put(bool),
    Apply(Option<Operator>, Target),
}

#[derive(Default)]
struct Counts {
    expires: Option<Instant>,
    digits: usize,
    operator: usize,
}

impl Counts {
    // Codex caps a single count at three digits, including multiplied
    // counts. This bounds insertion work for a single repeated paste.
    const MAX: usize = 999;
    fn active(&self, now: Instant) -> bool {
        self.operator != 0 || self.digits != 0 && self.expires.is_none_or(|t| now < t)
    }

    fn digit(&mut self, key: KeyEvent, now: Instant, operator: bool) -> bool {
        if !self.active(now) {
            *self = Self::default();
        }
        self.expires = None;
        let KeyCode::Char(c @ '0'..='9') = key.code else {
            return false;
        };
        if !key.modifiers.is_empty() || c == '0' && self.digits == 0 {
            return false;
        }
        self.digits = (self.digits * 10 + (c as u8 - b'0') as usize).min(Self::MAX);
        if !operator {
            self.expires = Some(now + Duration::from_secs(10));
        }
        true
    }
    fn take(&mut self) -> usize {
        let count = std::mem::take(self);
        (count.operator.max(1) * count.digits.max(1)).min(Self::MAX)
    }
}

#[derive(Default)]
pub(super) struct Vim {
    enabled: bool,
    mode: Mode,
    pending: Option<Pending>,
    counts: Counts,
    pub(super) search: search::Search,
    insert: insert::Insertion,
    last: Option<insert::Change>,
}

impl Vim {
    pub(super) fn enabled(&self) -> bool {
        self.enabled
    }
    pub(super) fn normal(&self) -> bool {
        self.enabled && self.mode == Mode::Normal
    }
    pub(super) fn replacing(&self) -> bool {
        self.enabled && self.mode == Mode::Replace
    }
    pub(super) fn label(&self) -> Option<&'static str> {
        self.enabled.then_some(match self.mode {
            Mode::Insert => "INSERT",
            Mode::Normal => "NORMAL",
            Mode::Replace => "REPLACE",
        })
    }

    fn contexts(&self) -> &'static [Context] {
        if !self.normal() || self.search.input.is_some() {
            return &[];
        }
        match self.pending {
            Some(Pending::Object(..)) => &[Context::VimTextObject],
            Some(Pending::Operator(_)) => &[Context::VimOperator, Context::VimSearch],
            Some(Pending::Replace | Pending::Find(..)) => &[],
            None => &[Context::VimNormal, Context::VimSearch],
        }
    }

    fn action(&self, key: &KeyEvent) -> Option<Action> {
        let contexts = self.contexts();
        let map = keymap::current();
        keymap::ACTIONS
            .iter()
            .find(|s| contexts.contains(&s.context) && map.matches(s.action, key))
            .map(|s| s.action)
    }

    pub(super) fn reset(&mut self) {
        let last = self.last.take();
        *self = Self {
            enabled: self.enabled,
            last,
            ..Self::default()
        };
    }
}

impl ChatComposer {
    pub(crate) fn insert_cursor(&self) -> bool {
        self.vim.enabled && self.vim.mode == Mode::Insert
    }

    pub(crate) fn vim_enabled(&self) -> bool {
        self.vim.enabled
    }

    pub(crate) fn set_vim_enabled(&mut self, enabled: bool) {
        if self.vim.enabled == enabled {
            return;
        }
        self.flush_pending_paste();
        self.finish_insert();
        self.vim.reset();
        self.vim.enabled = enabled;
        if !self.history_search_active() {
            self.textarea.set_highlights(Vec::new());
        }
        self.sync_popups();
    }

    pub(crate) fn vim_contexts(&self) -> &'static [Context] {
        if self.history_search_active() || self.attachment_selected() {
            &[]
        } else {
            self.vim.contexts()
        }
    }

    pub(crate) fn vim_owns(&self, key: &KeyEvent, now: Instant) -> bool {
        if !self.vim.enabled || self.history_search_active() || self.attachment_selected() {
            return false;
        }
        if self.vim.search.input.is_some() {
            return true;
        }
        if !self.vim.normal() {
            return key.code == KeyCode::Esc;
        }
        if self.vim.pending.is_some() || self.vim.counts.active(now) {
            return true;
        }
        if key.code == KeyCode::Esc {
            return false;
        }
        if self.is_empty()
            && key.code == KeyCode::Char('?')
            && self.prefix != Prefix::Inline
            && keymap::matches(Action::ShowShortcuts, key)
        {
            return false;
        }
        matches!(key.code,KeyCode::Char(_) if !crate::key_hint::has_ctrl_or_alt(key.modifiers))
            || self.vim.action(key).is_some()
    }

    pub(super) fn vim_key(&mut self, key: KeyEvent, now: Instant) -> bool {
        if !self.vim_owns(&key, now) {
            return false;
        }
        if self.vim.search.input.is_some() {
            self.vim_query_key(key);
        } else if !self.vim.normal() {
            self.active_popup = ActivePopup::None;
            self.leave_insert();
        } else {
            self.handle_normal(key, now);
        }
        self.update_vim_matches();
        self.sync_popups();
        true
    }

    fn leave_insert(&mut self) {
        self.finish_insert();
        self.vim.mode = Mode::Normal;
        let at = self.textarea.cursor();
        if at > self.textarea.beginning_of_current_line() {
            self.textarea
                .set_cursor(self.textarea.prev_atomic_boundary(at));
        }
        self.textarea.clear_selection();
    }

    fn handle_normal(&mut self, key: KeyEvent, now: Instant) {
        let pending = self.vim.pending;
        if matches!(pending, None | Some(Pending::Operator(_)))
            && self.vim.counts.digit(key, now, pending.is_some())
        {
            return;
        }
        if key.code == KeyCode::Esc {
            self.vim.pending = None;
            self.vim.counts = Counts::default();
            return;
        }
        if pending.is_none()
            && self.is_empty()
            && self.prefix != Prefix::Inline
            && key.modifiers.is_empty()
            && matches!(key.code, KeyCode::Char('!') | KeyCode::Char('/'))
        {
            self.vim.mode = Mode::Insert;
            self.vim.counts = Counts::default();
            self.edit_key(key, now);
            return;
        }
        let action = self.vim.action(&key).or_else(|| {
            (matches!(pending, Some(Pending::Operator(Operator::Change)))
                && keymap::matches(Action::VimStartChangeOperator, &key))
            .then_some(Action::VimStartChangeOperator)
        });
        if matches!(pending, None | Some(Pending::Operator(_))) && self.start_vim_search(action) {
            return;
        }
        self.vim.pending = None;
        match pending {
            Some(Pending::Replace | Pending::Find(..)) => self.literal_target(pending, key),
            Some(Pending::Object(operator, scope)) => {
                if let Some(object) = text_object(action) {
                    self.run_vim(Command::Apply(
                        Some(operator),
                        Target::Object(object, scope),
                    ));
                }
            }
            _ => {
                let op = match pending {
                    Some(Pending::Operator(op)) => Some(op),
                    _ => None,
                };
                if let Some(action) = action {
                    self.vim_action(action, op);
                }
            }
        }
        if self.vim.pending.is_none() {
            self.vim.counts = Counts::default();
        }
    }

    fn literal_target(&mut self, pending: Option<Pending>, key: KeyEvent) {
        let ch = match (key.code, key.modifiers) {
            (KeyCode::Char(ch), KeyModifiers::NONE) => ch,
            (KeyCode::Char(ch), KeyModifiers::SHIFT) => ch.to_ascii_uppercase(),
            (KeyCode::Enter, _) => '\n',
            _ => return,
        };
        match pending {
            Some(Pending::Replace) if !ch.is_control() || ch == '\n' => {
                self.run_vim(Command::Replace(ch))
            }
            Some(Pending::Find(motion, op)) => {
                self.run_vim(Command::Apply(op, Target::Find(motion, ch)))
            }
            _ => (),
        }
    }
}

fn text_object(action: Option<Action>) -> Option<TextObject> {
    Some(match action? {
        Action::VimObjectWord => TextObject::Word,
        Action::VimObjectBigWord => TextObject::BigWord,
        Action::VimObjectParentheses => TextObject::Parentheses,
        Action::VimObjectBrackets => TextObject::Brackets,
        Action::VimObjectBraces => TextObject::Braces,
        Action::VimObjectDoubleQuote => TextObject::DoubleQuote,
        Action::VimObjectSingleQuote => TextObject::SingleQuote,
        Action::VimObjectBacktick => TextObject::Backtick,
        _ => return None,
    })
}

#[cfg(test)]
mod tests;
