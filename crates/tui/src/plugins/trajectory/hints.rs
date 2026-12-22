use super::*;
use crate::footer_hint::{Footer, Hint};
use crate::keymap::{self, Action as Binding};
use crate::shortcut_help::{group_lines, label, Group, Shortcut};
use crate::style::session_title_color;
use input::Action;
use ratatui::{
    buffer::Buffer,
    crossterm::event::KeyCode,
    style::{Color, Stylize},
    text::Line,
    widgets::{Paragraph, Widget},
};

fn key_label(binding: Binding) -> Option<String> {
    keymap::hint(binding)
        .map(label)
        .or_else(|| keymap::current().primary_label(binding))
}

fn shortcut_group(title: &'static str, shortcuts: &[(&str, &'static str)]) -> Group {
    Group {
        title,
        entries: shortcuts
            .iter()
            .map(|(key, action)| Shortcut {
                key: (*key).to_owned(),
                action,
            })
            .collect(),
    }
}

impl View {
    pub(super) fn draw_help(&mut self, area: Rect, buf: &mut Buffer) {
        self.layout.list = Rect {
            y: area.y.saturating_add(1),
            height: area.height.saturating_sub(1),
            ..area
        };
        let mut nav = shortcut_group(
            "Navigate",
            &[
                ("Tab / Shift+Tab", "Switch tabs"),
                ("← →", "Fold / expand"),
                ("Enter", "Inspect row"),
                ("Esc", "Back one level"),
            ],
        );
        for (binding, description) in [
            (Binding::ScrollUp, "Previous row"),
            (Binding::ScrollDown, "Next row"),
            (Binding::PageUp, "Previous page"),
            (Binding::PageDown, "Next page"),
            (Binding::JumpTop, "Read earlier records"),
            (Binding::JumpBottom, "Follow latest activity"),
        ] {
            if let Some(key) = key_label(binding) {
                nav.entries.push(Shortcut {
                    key,
                    action: description,
                });
            }
        }
        let search = shortcut_group(
            "Search & details",
            &[
                ("/", "Find in history"),
                ("n / N", "Older / newer hit"),
                ("d", "Compare changes"),
                ("g", "Related tool or terminal"),
                ("[ / ]", "Request before / after"),
                ("c", "Copy loaded detail"),
                ("Enter", "Load more detail"),
                ("r", "Reload"),
                ("?", "Toggle this help"),
            ],
        );
        let chart = shortcut_group(
            "Timeline & pointer",
            &[
                ("m", "Order / clock / active"),
                ("+ / -", "Zoom in / out"),
                ("h / l", "Pan left / right"),
                ("v", "Start or finish a range"),
                ("0", "Reset zoom and range"),
                ("Drag", "Select a range"),
                ("Hover", "Show timing"),
                ("Click", "Select or fold"),
                ("Wheel", "Scroll or zoom the plot"),
            ],
        );
        if area.width >= 92 && self.detail.is_some() {
            nav.entries.extend(crate::shortcut_help::divider_keys());
            nav.entries.push(Shortcut {
                key: "Drag │".into(),
                action: "Resize panes",
            });
        }
        let mut lines = crate::wrapping::word_wrap_lines(
            group_lines(&[nav, search, chart], area.width),
            usize::from(area.width),
        );
        let height = usize::from(self.layout.list.height);
        let offset = self.help.get_or_insert(0);
        *offset = (*offset).min(lines.len().saturating_sub(height));
        let mut content = vec![Line::from("Trajectory shortcuts").bold().fg(Color::White)];
        content.extend(lines.drain(*offset..).take(height));
        Paragraph::new(content).render(area, buf);
    }

    pub(super) fn draw_query(&self, area: Rect, buf: &mut Buffer) {
        if let Some(query) = &self.editing {
            let line = Line::from(vec![
                "Find  ".bold().fg(session_title_color()),
                query.clone().into(),
                "▏".bold(),
            ]);
            if line.width() > usize::from(area.width) {
                line.right_aligned().render(area, buf);
            } else {
                line.render(area, buf);
            }
        }
    }

    pub(super) fn footer(&self, area: Rect) -> Footer<Action> {
        let mut hints = Vec::new();
        let single = |name: &str, label: &str, code, priority| {
            Hint::keys([(name, Action::Key(code))], label, priority)
        };
        let scroll = |label: &str, priority| {
            let arrows = [
                (Binding::ScrollUp, KeyCode::Up),
                (Binding::ScrollDown, KeyCode::Down),
            ]
            .into_iter()
            .filter_map(|(binding, code)| Some((key_label(binding)?, Action::Key(code))))
            .collect::<Vec<_>>();
            (!arrows.is_empty()).then(|| Hint::keys(arrows, label, priority))
        };
        let short = |description: &str| {
            crate::footer_hint::shortcut("Esc", description).width() > usize::from(area.width)
        };
        let reserve = if self.help.is_some() {
            hints.push(single(
                "Esc",
                if short("close help") {
                    "close"
                } else {
                    "close help"
                },
                KeyCode::Esc,
                9,
            ));
            hints.extend(scroll("scroll", 1));
            let pages = [
                (Binding::PageUp, KeyCode::PageUp),
                (Binding::PageDown, KeyCode::PageDown),
            ]
            .into_iter()
            .filter_map(|(binding, code)| Some((key_label(binding)?, Action::Key(code))))
            .collect::<Vec<_>>();
            if !pages.is_empty() {
                hints.push(Hint::keys(pages, "page", 0));
            }
            2
        } else if self.editing.is_some() {
            hints.push(single("Esc", "cancel", KeyCode::Esc, 9));
            hints.push(single("Enter", "find", KeyCode::Enter, 7));
            2
        } else if let Some(inspector) = &self.detail {
            hints.push(single("Esc", "back", KeyCode::Esc, 9));
            if self.sections().len() > 1 {
                hints.push(single("Tab", "section", KeyCode::Tab, 5));
            }
            if inspector.next.is_some() && inspector.pending.is_none() {
                hints.push(single("Enter", "more", KeyCode::Enter, 7));
            }
            if !inspector.text.is_empty() {
                hints.push(single("c", "copy", KeyCode::Char('c'), 4));
            }
            hints.push(single("?", "help", KeyCode::Char('?'), 6));
            hints.extend(scroll("scroll", 3));
            hints.push(single("r", "reload", KeyCode::Char('r'), 2));
            // Leave space for the main tabs, section tabs, and the detail.
            3
        } else {
            if self.search.is_some() {
                hints.push(single(
                    "Esc",
                    if short("end search") {
                        "back"
                    } else {
                        "end search"
                    },
                    KeyCode::Esc,
                    9,
                ));
                hints.push(Hint::keys(
                    [
                        ("n", Action::Key(KeyCode::Char('n'))),
                        ("N", Action::Key(KeyCode::Char('N'))),
                    ],
                    "hits",
                    6,
                ));
            } else if self.timeline.has_range() {
                hints.push(single(
                    "Esc",
                    if short("clear range") {
                        "back"
                    } else {
                        "clear range"
                    },
                    KeyCode::Esc,
                    9,
                ));
            } else {
                hints.push(single("Esc", "close", KeyCode::Esc, 9));
            }
            hints.push(single("?", "help", KeyCode::Char('?'), 6));
            hints.push(single("Tab", "view", KeyCode::Tab, 5));
            if self.selected_entry().is_some() {
                hints.push(single("Enter", "detail", KeyCode::Enter, 7));
            }
            hints.push(single("/", "find", KeyCode::Char('/'), 4));
            hints.push(single("m", "scale", KeyCode::Char('m'), 1));
            if self.tab == Tab::Trajectory {
                hints.push(Hint::keys(
                    [
                        ("←", Action::Key(KeyCode::Left)),
                        ("→", Action::Key(KeyCode::Right)),
                    ],
                    "fold",
                    2,
                ));
            } else {
                hints.push(Hint::keys(
                    [
                        ("[", Action::Key(KeyCode::Char('['))),
                        ("]", Action::Key(KeyCode::Char(']'))),
                    ],
                    "requests",
                    2,
                ));
                if self
                    .sections()
                    .iter()
                    .any(|(s, _)| *s == DetailSection::Changes)
                {
                    hints.push(single("d", "changes", KeyCode::Char('d'), 4));
                }
            }
            hints.extend(scroll("select", 3));
            if let Some(end) = key_label(Binding::JumpBottom) {
                hints.push(single(&end, "follow", KeyCode::End, 2));
            }
            hints.push(single("r", "reload", KeyCode::Char('r'), 2));
            2
        };
        let available = if area.height > 1 {
            area.height.saturating_sub(reserve).max(1)
        } else {
            0
        };
        Footer::fit_keys(hints, area.width, available)
    }
}
