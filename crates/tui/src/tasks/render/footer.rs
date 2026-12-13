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
        let mut add = |key, keys: &str, label: &str, priority| {
            hints.push(Hint::key(keys, label, Some(Target::Key(key)), priority));
        };
        if let Some(output) = &self.output {
            add(KeyCode::Up, "↑/↓", "scroll", 4);
            add(KeyCode::PageDown, "pgup/pgdn", "page", 3);
            add(KeyCode::Home, "home", "first", 2);
            add(
                KeyCode::End,
                "end",
                if output.active() { "follow" } else { "last" },
                7,
            );
            if self.can_close() {
                add(KeyCode::Char('x'), "x", "stop", 5);
            }
            add(KeyCode::Char('?'), "?", "help", 6);
            add(KeyCode::Esc, "esc", "back", 9);
            return Footer::fit(hints, area.width, area.height.saturating_sub(6).max(1));
        }
        if !self.single_detail() {
            add(KeyCode::Tab, "←/→", "switch", 2);
            if self.len() > 1 {
                add(KeyCode::Down, "↑/↓", "select", 1);
            }
        }
        if has_rows {
            let label = match (self.screen.split || self.in_details, self.section) {
                _ if self.focus.is_some() => "jump",
                (false, _) => "details",
                (_, Section::Agents) => "open",
                (_, Section::Terminals) => "output",
            };
            add(KeyCode::Enter, "enter", label, 7);
        }
        if !self.screen.links.is_empty() {
            add(KeyCode::Char(']'), "[/]", "related", 2);
        }
        if self.can_close() {
            let label = if self.section == Section::Terminals {
                "stop"
            } else {
                "close"
            };
            add(KeyCode::Char('x'), "x", label, 4);
        }
        if self.can_stop_root() {
            add(KeyCode::Char('X'), "X", "stop root terminals", 3);
        }
        if self.can_resume() {
            add(KeyCode::Char('r'), "r", "resume wakes", 5);
        }
        add(KeyCode::Char('?'), "?", "help", 6);
        add(
            KeyCode::Esc,
            "esc",
            if self.focus.is_some() {
                "unfocus"
            } else {
                "back"
            },
            9,
        );
        Footer::fit(hints, area.width, area.height.saturating_sub(6).max(1))
    }
}
