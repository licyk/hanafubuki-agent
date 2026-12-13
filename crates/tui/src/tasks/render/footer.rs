use ratatui::{
    buffer::Buffer, crossterm::event::KeyCode, layout::Rect, style::Stylize, text::Line,
    widgets::Widget,
};

use super::super::{Section, Target, Tasks};
use crate::footer_hint::{shortcut, HintLine};

struct Hint {
    line: Line<'static>,
    key: Option<KeyCode>,
    priority: u8,
}

pub(super) struct Footer {
    rows: Vec<HintLine>,
    hints: Vec<Hint>,
}

impl Tasks {
    pub(super) fn footer(&self, area: Rect) -> Footer {
        let mut hints = vec![];
        let has_rows = self.output.is_none() && self.len() > 0;
        if has_rows {
            hints.push(Hint {
                line: Line::from(format!("{}/{}", self.selected() + 1, self.len()).dim()),
                key: None,
                priority: 3,
            });
        }
        let mut add = |key, keys: &str, label: &str, priority| {
            let line = shortcut(keys, label);
            if line.width() <= usize::from(area.width) {
                hints.push(Hint {
                    line,
                    key: Some(key),
                    priority,
                });
            }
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
            return Footer::fit(hints, area);
        }
        if !self.in_details {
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
        Footer::fit(hints, area)
    }
}

impl Footer {
    fn fit(mut hints: Vec<Hint>, area: Rect) -> Self {
        // Keep most of a short screen available to the selected task.
        let max_rows = usize::from((area.height / 5).clamp(1, 3));
        loop {
            let rows = HintLine::wrapped(hints.iter().map(|hint| hint.line.clone()), area.width);
            if rows.len() <= max_rows {
                return Self { rows, hints };
            }
            let (index, _) = hints
                .iter()
                .enumerate()
                .min_by_key(|(_, hint)| hint.priority)
                .unwrap();
            hints.remove(index);
        }
    }

    pub(super) fn height(&self) -> u16 {
        self.rows.len() as u16
    }

    pub(super) fn paint(self, area: Rect, buf: &mut Buffer, tasks: &mut Tasks) {
        let mut actions = self.hints.into_iter();
        for (y, hint) in (area.y..area.bottom()).zip(self.rows) {
            hint.line.render(Rect::new(area.x, y, area.width, 1), buf);
            for (columns, action) in hint.items.into_iter().zip(&mut actions) {
                let Some(key) = action.key else { continue };
                let rect = Rect::new(area.x + columns.start, y, columns.end - columns.start, 1);
                tasks.screen.hits.push((rect, Target::Key(key)));
            }
        }
    }
}
