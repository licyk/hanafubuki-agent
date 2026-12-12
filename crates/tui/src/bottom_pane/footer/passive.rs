// Modified from OpenAI Codex e03a040551 (Apache-2.0).

//! A mode label and the bindings that actually apply to this draft.
//! Try a shorter mode label before dropping a lower-priority action.

use crate::key_hint;
use crate::keymap::{self, Action};
use ratatui::style::Stylize;
use ratatui::text::Line;

#[derive(Debug, Copy, Clone)]
pub(crate) enum DraftHints {
    Action(&'static str, bool),
    Shell(&'static str, bool),
    Popup(Option<&'static str>, Option<&'static str>),
    Attachment,
    Restricted(&'static str),
}

impl DraftHints {
    pub(super) fn lines(self, width: u16) -> Vec<Line<'static>> {
        let mut hints = Vec::new();
        let mut push = |action, label| {
            if let Some(key) = keymap::current().primary_label(action) {
                hints.push(Line::from(key_hint::hint_spans(&key, label)));
            }
        };
        match self {
            Self::Shell(verb, busy) | Self::Action(verb, busy) => {
                push(Action::Submit, verb);
                if busy && verb != "queue" {
                    push(Action::Queue, "queue");
                }
            }
            Self::Restricted(reason) => return vec![Line::from(reason.dim())],
            Self::Attachment => {
                push(Action::DeleteForward, "remove");
                hints.push(key_hint::hint_line("esc back"));
            }
            Self::Popup(submit, tab) => {
                if let Some(verb) = submit {
                    push(Action::Submit, verb);
                }
                if let Some(verb) = tab {
                    push(Action::Queue, verb);
                }
                hints.push(key_hint::hint_line("esc close"));
            }
        }
        if matches!(self, Self::Shell(..)) {
            let long = Line::from(vec![
                "Shell mode".light_red().bold(),
                " · session sandbox".dim(),
            ]);
            let combined = long.width() + hints.iter().map(|line| line.width() + 3).sum::<usize>();
            let mode = if combined <= usize::from(width) {
                long
            } else {
                Line::from("Shell".light_red().bold())
            };
            hints.insert(0, mode);
        }
        let mut rows = vec![Line::default()];
        for hint in hints {
            let row = rows.last_mut().expect("first row");
            if row.width() == 0 {
                *row = hint;
            } else if row.width() + 3 + hint.width() <= usize::from(width) {
                row.push_span(" · ".dim());
                row.extend(hint.spans);
            } else if rows.len() < 2 {
                rows.push(hint);
            }
        }
        rows
    }

    pub(crate) fn message(busy: bool, held: bool) -> Self {
        let verb = if held {
            "queue"
        } else if busy {
            "steer"
        } else {
            "send"
        };
        Self::Action(verb, busy)
    }

    pub(crate) fn shell(busy: bool, held: bool, empty: bool) -> Self {
        Self::Shell(
            if empty {
                "help"
            } else if held {
                "queue"
            } else {
                "run"
            },
            busy,
        )
    }
}
