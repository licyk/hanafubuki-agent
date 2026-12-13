use super::{Target, Tasks};
use crate::{
    footer_hint::{shortcut, HintLine},
    shortcut_help::{group_lines, Group, Shortcut},
    wrapping::word_wrap_lines,
};
use ratatui::{
    buffer::Buffer,
    crossterm::event::KeyCode,
    layout::{Constraint, Layout, Rect},
    style::Stylize,
    text::Line,
    widgets::Widget,
};

impl Tasks {
    pub(super) fn render_help(&mut self, area: Rect, buf: &mut Buffer) {
        let [title, body, keys] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Min(1),
            Constraint::Length(1),
        ])
        .areas(area);
        Line::from("Background task shortcuts".bold()).render(title, buf);
        let groups = [
            group(
                "Navigate",
                &[
                    ("←/→", "Agents / Terminals"),
                    ("tab/shift+tab", "Switch section"),
                    ("↑/↓, k/j", "Select or scroll"),
                    ("enter", "Details, open or view output"),
                    ("[/]", "Previous / next related task"),
                    ("enter", "Jump to focused task"),
                    ("esc", "Unfocus or go back"),
                ],
            ),
            group(
                "Read",
                &[
                    ("pgup/pgdn", "Scroll one page"),
                    ("home/end", "First / last line"),
                    ("↑/↓", "Scroll output and pause follow"),
                    ("end", "Follow output"),
                    ("?", "Show shortcuts"),
                    ("esc", "Close help"),
                ],
            ),
            group(
                "Control",
                &[
                    ("x", "Close agent tree or stop terminal"),
                    ("X", "Stop main conversation terminals"),
                    ("r", "Resume paused wakes"),
                    ("y/n", "Confirm / cancel"),
                ],
            ),
        ];
        let lines = word_wrap_lines(
            group_lines(groups, body.width),
            usize::from(body.width.max(1)),
        );
        self.screen.details = body;
        self.screen.detail_max = lines.len().saturating_sub(usize::from(body.height));
        let top = self.help.unwrap_or_default().min(self.screen.detail_max);
        self.help = Some(top);
        for (rect, line) in body.rows().zip(lines.into_iter().skip(top)) {
            line.render(rect, buf);
        }
        let footer = HintLine::new(
            [
                shortcut(
                    "esc",
                    if keys.width < 16 {
                        "close"
                    } else {
                        "close help"
                    },
                ),
                shortcut("↑/↓", "scroll"),
                shortcut("pgup/pgdn", "page"),
            ],
            keys.width,
        );
        footer.line.render(keys, buf);
        for (range, key) in
            footer
                .items
                .into_iter()
                .zip([KeyCode::Esc, KeyCode::Down, KeyCode::PageDown])
        {
            self.screen.hits.push((
                Rect::new(keys.x + range.start, keys.y, range.end - range.start, 1),
                Target::Key(key),
            ));
        }
    }
}

fn group(title: &'static str, rows: &[(&str, &'static str)]) -> Group {
    Group {
        title,
        entries: rows
            .iter()
            .map(|&(key, action)| Shortcut {
                key: key.into(),
                action,
            })
            .collect(),
    }
}
