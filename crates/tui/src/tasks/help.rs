use super::{Target, Tasks};
use crate::{
    footer_hint::{Footer, Hint},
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
        let footer = Footer::fit_keys(
            vec![
                Hint::key(
                    "esc",
                    if area.width < 16 {
                        "close"
                    } else {
                        "close help"
                    },
                    Some(Target::Key(KeyCode::Esc)),
                    3,
                )
                .grouped(),
                Hint::keys(
                    [
                        ("↑", Target::Key(KeyCode::Up)),
                        ("↓", Target::Key(KeyCode::Down)),
                    ],
                    "scroll",
                    2,
                ),
                Hint::keys(
                    [
                        ("pgup", Target::Key(KeyCode::PageUp)),
                        ("pgdn", Target::Key(KeyCode::PageDown)),
                    ],
                    "page",
                    1,
                ),
            ],
            area.width,
            area.height.saturating_sub(2),
        );
        let [title, body, keys] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Min(1),
            Constraint::Length(footer.height()),
        ])
        .areas(area);
        Line::from("Background task shortcuts".bold()).render(title, buf);
        let mut groups = [
            group(
                "Navigate",
                &[
                    (
                        label(&[KeyCode::Left, KeyCode::Right]),
                        "Agents / Terminals",
                    ),
                    (label(&[KeyCode::Tab, KeyCode::BackTab]), "Switch section"),
                    (label(&[KeyCode::Up, KeyCode::Down]), "Select or scroll"),
                    (label(&[KeyCode::Enter]), "Details, open or view output"),
                    (
                        label(&[KeyCode::Char('['), KeyCode::Char(']')]),
                        "Previous / next related task",
                    ),
                    (label(&[KeyCode::Enter]), "Jump to focused task"),
                    (label(&[KeyCode::Esc]), "Unfocus or go back"),
                ],
            ),
            group(
                "Read",
                &[
                    (
                        label(&[KeyCode::PageUp, KeyCode::PageDown]),
                        "Scroll one page",
                    ),
                    (label(&[KeyCode::Home, KeyCode::End]), "First / last line"),
                    (
                        label(&[KeyCode::Up, KeyCode::Down]),
                        "Scroll output and pause follow",
                    ),
                    (label(&[KeyCode::End]), "Follow output"),
                    ("?".into(), "Show shortcuts"),
                    (label(&[KeyCode::Esc]), "Close help"),
                ],
            ),
            group(
                "Control",
                &[
                    (
                        label(&[KeyCode::Char('x')]),
                        "Close agent tree or stop terminal",
                    ),
                    (label(&[KeyCode::Char('X')]), "Stop all listed terminals"),
                    (label(&[KeyCode::Char('r')]), "Resume paused wakes"),
                    (
                        label(&[KeyCode::Char('y'), KeyCode::Char('n')]),
                        "Confirm / cancel",
                    ),
                ],
            ),
        ];
        if self.output.is_none() && self.len() > 0 && super::render::fits(area.width) {
            groups[0]
                .entries
                .extend(crate::shortcut_help::divider_keys());
        }
        let lines = word_wrap_lines(
            group_lines(&groups, body.width),
            usize::from(body.width.max(1)),
        );
        self.screen.details = body;
        self.screen.detail_max = lines.len().saturating_sub(usize::from(body.height));
        let top = self.help.unwrap_or_default().min(self.screen.detail_max);
        self.help = Some(top);
        for (rect, line) in body.rows().zip(lines.into_iter().skip(top)) {
            line.render(rect, buf);
        }
        self.screen.hits.extend(footer.paint(keys, buf));
    }
}

/// The key hint label of keys (`enter`, `↑`, `shift + tab`), joined by `/`.
fn label(keys: &[KeyCode]) -> String {
    keys.iter()
        .map(|&code| crate::shortcut_help::label(crate::key_hint::plain(code)).replace(" + ", "+"))
        .collect::<Vec<_>>()
        .join("/")
}

fn group(title: &'static str, rows: &[(String, &'static str)]) -> Group {
    Group {
        title,
        entries: rows
            .iter()
            .map(|(key, action)| Shortcut {
                key: key.clone(),
                action,
            })
            .collect(),
    }
}
