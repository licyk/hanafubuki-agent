use ratatui::{crossterm::event::KeyCode, layout::Rect, style::Stylize, text::Line};

use super::super::{Section, Target, Tasks};
use crate::footer_hint::{Footer, Hint};

impl Tasks {
    pub(super) fn footer(&self, area: Rect) -> Footer<Target> {
        let mut hints = vec![];
        let has_rows = self.output.is_none() && self.len() > 0;
        if has_rows {
            hints.push(Hint {
                line: Line::from(format!("{}/{}", self.selected() + 1, self.len()).dim()),
                action: None,
                priority: 3,
            });
        }
        let single = |key, keys: &str, label: &str, priority| {
            Hint::keys([(keys, Target::Key(key))], label, priority)
        };
        let vertical = |label: &str, priority| {
            Hint::keys(
                [
                    ("↑", Target::Key(KeyCode::Up)),
                    ("↓", Target::Key(KeyCode::Down)),
                ],
                label,
                priority,
            )
        };
        if let Some(output) = &self.output {
            hints.push(vertical("scroll", 4));
            hints.push(Hint::keys(
                [
                    ("pgup", Target::Key(KeyCode::PageUp)),
                    ("pgdn", Target::Key(KeyCode::PageDown)),
                ],
                "page",
                3,
            ));
            hints.push(single(KeyCode::Home, "home", "first", 2));
            hints.push(single(
                KeyCode::End,
                "end",
                if output.active() { "follow" } else { "last" },
                7,
            ));
            if self.can_close() {
                hints.push(single(KeyCode::Char('x'), "x", "stop", 5));
            }
            hints.push(single(KeyCode::Char('?'), "?", "help", 6));
            hints.push(single(KeyCode::Esc, "esc", "back", 9));
            return Footer::fit_keys(hints, area.width, area.height.saturating_sub(6).max(1));
        }
        if !self.single_detail() {
            hints.push(
                Hint::keys(
                    [
                        ("←", Target::Key(KeyCode::Left)),
                        ("→", Target::Key(KeyCode::Right)),
                    ],
                    "switch",
                    2,
                )
                .label_action(Target::Key(KeyCode::Tab)),
            );
            if self.len() > 1 {
                hints.push(vertical("select", 1));
            }
        }
        if has_rows {
            let label = match (self.screen.split || self.in_details, self.section) {
                _ if self.focus.is_some() => "jump",
                (false, _) => "details",
                (_, Section::Agents) => "open",
                (_, Section::Terminals) => "output",
            };
            hints.push(single(KeyCode::Enter, "enter", label, 7));
        }
        if !self.screen.links.is_empty() {
            hints.push(Hint::keys(
                [
                    ("[", Target::Key(KeyCode::Char('['))),
                    ("]", Target::Key(KeyCode::Char(']'))),
                ],
                "related",
                2,
            ));
        }
        if self.can_close() {
            let label = if self.section == Section::Terminals {
                "stop"
            } else {
                "close"
            };
            hints.push(single(KeyCode::Char('x'), "x", label, 4));
        }
        if self.can_stop_all() {
            hints.push(single(KeyCode::Char('X'), "X", "stop all terminals", 3));
        }
        if self.can_resume() {
            hints.push(single(KeyCode::Char('r'), "r", "resume wakes", 5));
        }
        hints.push(single(KeyCode::Char('?'), "?", "help", 6));
        hints.push(single(
            KeyCode::Esc,
            "esc",
            if self.focus.is_some() {
                "unfocus"
            } else {
                "back"
            },
            9,
        ));
        Footer::fit_keys(hints, area.width, area.height.saturating_sub(6).max(1))
    }
}
