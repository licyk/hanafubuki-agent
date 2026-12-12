use super::*;
use crate::footer_hint::{shortcut, HintLine};
use crate::keymap::{self, Action as Binding};
use crate::shortcut_help::{group_lines, label, Group, Shortcut};
use crate::style::session_title_color;
use input::Action;
use ratatui::{
    buffer::Buffer,
    crossterm::event::KeyCode,
    style::Stylize,
    text::Line,
    widgets::{Paragraph, Widget},
};

fn keys(up: Binding, down: Binding) -> String {
    [up, down]
        .into_iter()
        .filter_map(keymap::hint)
        .map(label)
        .collect::<Vec<_>>()
        .join(" ")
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
        self.layout.list = area;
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
            nav.push(keymap::hint(binding), description);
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
        let mut lines = group_lines([nav, search, chart], area.width);
        let height = usize::from(area.height.saturating_sub(2));
        let offset = self.help.get_or_insert(0);
        *offset = (*offset).min(lines.len().saturating_sub(height));
        let mut content = vec![Line::from("Trajectory shortcuts")
            .bold()
            .fg(session_title_color())];
        content.extend(lines.drain(*offset..).take(height));
        Paragraph::new(content).render(area, buf);
    }

    pub(super) fn footer(&mut self, area: Rect, buf: &mut Buffer) {
        if let Some(query) = &self.editing {
            let mut line = Line::from(vec![
                "Find  ".bold().fg(session_title_color()),
                query.clone().into(),
                "▏".bold(),
            ]);
            if line.width() + 31 < usize::from(area.width) {
                line.push_span("  ");
                line.extend(shortcut("Enter", "find").spans);
                line.push_span("  ");
                line.extend(shortcut("Esc", "cancel").spans);
            }
            let scroll = line.width().saturating_sub(usize::from(area.width));
            Paragraph::new(line)
                .scroll((0, scroll as u16))
                .render(area, buf);
            return;
        }
        let mut hints = Vec::new();
        let mut action = Vec::new();
        let mut add = |label: &str, description: &str, code: KeyCode| {
            if !label.is_empty() {
                hints.push(shortcut(label, description));
                action.push(code);
            }
        };
        let scroll = keys(Binding::ScrollUp, Binding::ScrollDown);
        if self.help.is_some() {
            add("Esc", "close help", KeyCode::Esc);
            // Only the close button acts on clicks in help.
            hints.push(shortcut(&scroll, "scroll"));
        } else if let Some(inspector) = &self.detail {
            add("Esc", "back", KeyCode::Esc);
            add("Tab", "section", KeyCode::Tab);
            if inspector.next.is_some() {
                add("Enter", "more", KeyCode::Enter);
            }
            add("c", "copy", KeyCode::Char('c'));
            add("?", "help", KeyCode::Char('?'));
            add(&scroll, "scroll", KeyCode::Down);
            add("r", "reload", KeyCode::Char('r'));
        } else {
            if self.search.is_some() {
                add("Esc", "end search", KeyCode::Esc);
                add("n / N", "hits", KeyCode::Char('n'));
            } else if self.timeline.has_range() {
                add("Esc", "clear range", KeyCode::Esc);
            } else {
                add("Esc", "close", KeyCode::Esc);
            }
            add("?", "help", KeyCode::Char('?'));
            add("Tab", "view", KeyCode::Tab);
            add("Enter", "detail", KeyCode::Enter);
            add("/", "find", KeyCode::Char('/'));
            add("m", "scale", KeyCode::Char('m'));
            if self.tab == Tab::Trajectory {
                add("← →", "fold", KeyCode::Left);
            } else {
                add("[ ]", "requests", KeyCode::Char(']'));
                add("d", "changes", KeyCode::Char('d'));
            }
            add(&scroll, "select", KeyCode::Down);
            if let Some(end) = keymap::hint(Binding::JumpBottom) {
                add(&label(end), "follow", KeyCode::End);
            }
            add("r", "reload", KeyCode::Char('r'));
        }
        let footer = HintLine::new(hints, area.width);
        footer.line.render(area, buf);
        for (range, key) in footer.items.into_iter().zip(action) {
            self.target(
                Rect::new(area.x + range.start, area.y, range.end - range.start, 1),
                Action::Key(key),
                buf,
            );
        }
    }

    pub(super) fn target(&mut self, rect: Rect, action: Action, buf: &mut Buffer) {
        if self.pointer.is_some_and(|p| rect.contains(p)) {
            buf.set_style(rect, crate::style::selection_style());
        }
        self.layout.targets.push((rect, action));
    }
}
