// Modified from OpenAI Codex e03a040551 (Apache-2.0).

//! A mode label and the bindings that actually apply to this draft.
//! Try a shorter mode label before dropping a lower-priority action.

use crate::footer_hint::Hint;
use crate::key_hint::{plain, KeyBinding};
use crate::keymap::Action;
use ratatui::crossterm::event::KeyCode;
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
    pub(super) fn hints(self, width: u16) -> Vec<Hint<KeyBinding>> {
        let mut hints = Vec::new();
        let mut push = |action, label, priority| {
            hints.extend(Hint::bound(action, label, priority));
        };
        match self {
            Self::Shell(verb, busy) | Self::Action(verb, busy) => {
                push(Action::Submit, verb, 7);
                if busy && verb != "queue" {
                    push(Action::Queue, "queue", 5);
                }
            }
            Self::Restricted(reason) => {
                return vec![Hint {
                    line: Line::from(reason.dim()),
                    action: None,
                    priority: 9,
                }]
            }
            Self::Attachment => {
                push(Action::DeleteForward, "remove", 7);
                hints.push(Hint::key("esc", "back", Some(plain(KeyCode::Esc)), 9));
            }
            Self::Popup(submit, tab) => {
                if let Some(verb) = submit {
                    push(Action::Submit, verb, 7);
                }
                if let Some(verb) = tab {
                    push(Action::Queue, verb, 5);
                }
                hints.push(Hint::key("esc", "close", Some(plain(KeyCode::Esc)), 9));
            }
        }
        if matches!(self, Self::Shell(..)) {
            let long = Line::from(vec![
                "Shell mode".light_red().bold(),
                " · session sandbox".dim(),
            ]);
            let combined = long.width()
                + hints
                    .iter()
                    .map(|hint| hint.line.width() + 3)
                    .sum::<usize>();
            let mode = if combined <= usize::from(width) {
                long
            } else {
                Line::from("Shell".light_red().bold())
            };
            hints.insert(
                0,
                Hint {
                    line: mode,
                    action: None,
                    priority: 8,
                },
            );
        }
        hints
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
