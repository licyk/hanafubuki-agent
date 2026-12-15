// Modified from OpenAI Codex cf3ff1530d82 (Apache-2.0).

mod chrome;
mod rows;

use crate::agent_bridge::NavigationAgent;
use crate::sidebar_files::{FileTarget, SidebarFiles};
use crate::style::selection_style;
use hanafubuki_agent_session_types::AgentSessionId;
use ratatui::{
    buffer::Buffer,
    layout::{Position, Rect},
    style::Style,
    text::Line,
    widgets::Widget,
};
use rows::Entry;
use std::collections::{HashMap, HashSet};

#[derive(Clone, PartialEq, Eq)]
pub(super) enum Choice {
    New,
    Main,
    Chat(AgentSessionId),
    Agent(AgentSessionId),
    File(FileTarget),
    Extension(String),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum FooterAction {
    Up,
    Down,
    Focus,
    Help,
    Open,
    Path,
    Archive,
    Back,
    Hide,
}

#[derive(Default)]
pub(super) struct Chooser {
    pub(super) running: bool,
    pub(super) opening: Option<super::Opening>,
    entries: Vec<Entry>,
    selected: usize,
    top: usize,
    height: usize,
    hits: Vec<(usize, Rect)>,
    wheel_scrolled: bool,
    can_start: bool,
    full_path: Option<(String, usize)>,
    footer: Vec<(Rect, FooterAction)>,
}

impl Chooser {
    pub(super) fn update(
        &mut self,
        parent: Option<AgentSessionId>,
        chats: &[(AgentSessionId, String)],
        saved: &[(AgentSessionId, String)],
        agents: &[NavigationAgent],
        files: &SidebarFiles,
        prompts: &HashMap<AgentSessionId, Option<String>>,
    ) {
        let selected = self.choice();
        self.can_start = parent.is_some();
        let mut entries = vec![Entry::new_chat(self.can_start)];
        if parent.is_some() {
            entries.push(Entry::main_agent());
        }
        let mut seen = HashSet::new();
        let start = entries.len();
        let chats: Vec<_> = chats
            .iter()
            .chain(saved)
            .filter(|(id, _)| seen.insert(*id))
            .collect();
        for (ordinal, (id, name)) in chats.iter().copied().enumerate() {
            let title = super::chat_label(name, ordinal, chats.len() > 1, "Side chat");
            entries.push(Entry::chat(
                *id,
                &title,
                prompts.get(id).and_then(Option::as_deref),
            ));
        }
        Entry::group(&mut entries, start, "Side chats");
        let start = entries.len();
        entries.extend(agents.iter().map(Entry::agent));
        Entry::group(&mut entries, start, "Subagents");
        let start = entries.len();
        entries.extend(
            files
                .entries()
                .iter()
                .map(|entry| Entry::file(entry, files)),
        );
        let group = if files.entries().iter().all(|entry| entry.is_markdown()) {
            "Markdown files"
        } else {
            "Files"
        };
        Entry::group(&mut entries, start, group);
        let start = entries.len();
        entries.extend(crate::commands::directory::sidebar().iter().map(|action| {
            Entry::new(
                Choice::Extension(action.name.clone()),
                "›",
                &action.description,
                Some(&action.name),
            )
        }));
        Entry::group(&mut entries, start, "Extensions");
        self.entries = entries;
        self.selected = selected
            .and_then(|choice| self.entries.iter().position(|e| e.choice == choice))
            .unwrap_or(0);
        self.hits.clear();
    }

    pub(super) fn choice(&self) -> Option<Choice> {
        self.entries
            .get(self.selected)
            .map(|row| row.choice.clone())
    }

    fn enabled(&self, index: usize) -> bool {
        let choice = &self.entries[index].choice;
        (self.can_start || !matches!(choice, Choice::New | Choice::Chat(_)))
            && !matches!(self.opening,Some(state) if state.busy(choice))
    }

    pub(super) fn visible_choice(&self) -> Option<Choice> {
        let choice = self.choice()?;
        (self.enabled(self.selected)
            && (!self.wheel_scrolled || self.hits.iter().any(|(i, _)| *i == self.selected)))
        .then_some(choice)
    }

    pub(in crate::app) fn visible_chat_ids(&self) -> impl Iterator<Item = AgentSessionId> + '_ {
        self.hits
            .iter()
            .filter_map(|(index, _)| match self.entries[*index].choice {
                Choice::Chat(id) => Some(id),
                _ => None,
            })
    }

    pub(super) fn show_path(&mut self) {
        if let Some(Choice::File(FileTarget::Document { path, .. } | FileTarget::Directory(path))) =
            self.visible_choice()
        {
            self.full_path = Some((path.to_string_lossy().into_owned(), 0));
        }
    }
    pub(super) fn path_visible(&self) -> bool {
        self.full_path.is_some()
    }
    pub(super) fn dismiss_path(&mut self) {
        self.full_path = None;
    }
    pub(super) fn footer_at(&self, pos: Position) -> Option<FooterAction> {
        crate::interaction::target_at(&self.footer, pos).copied()
    }

    pub(super) fn hover_targets(&self, rects: &mut Vec<Rect>) {
        rects.extend(self.footer.iter().map(|(rect, _)| *rect));
    }

    pub(super) fn hit(&self, pos: Position) -> Option<Rect> {
        self.hits
            .iter()
            .find_map(|(_, r)| r.contains(pos).then_some(*r))
    }
    pub(super) fn at(&self, pos: Position) -> Option<Choice> {
        let i = self.hits.iter().find(|(_, r)| r.contains(pos))?.0;
        Some(self.entries[i].choice.clone())
    }

    pub(super) fn select(&mut self, choice: &Choice) {
        if let Some((i, _)) = self
            .hits
            .iter()
            .find(|(i, _)| self.entries[*i].choice == *choice)
        {
            self.selected = *i;
            self.wheel_scrolled = false;
        }
    }

    pub(super) fn step(&mut self, delta: isize) {
        if self.entries.is_empty() {
            return;
        }
        let row = &self.entries[self.selected].lines;
        let next = match delta {
            isize::MIN => 0,
            isize::MAX => self.entries.len() - 1,
            d if d < 0 && row.start >= 1 + self.top + self.height => {
                self.hits.last().map_or(self.selected, |(i, _)| *i)
            }
            d if d > 0 && row.end <= 1 + self.top => {
                self.hits.first().map_or(self.selected, |(i, _)| *i)
            }
            d if d < -1 => self
                .entries
                .partition_point(|e| e.lines.end <= row.start.saturating_sub(self.height))
                .min(self.selected.saturating_sub(1)),
            d if d > 1 => self
                .entries
                .partition_point(|e| e.lines.start <= row.start + self.height)
                .saturating_sub(1)
                .max((self.selected + 1).min(self.entries.len() - 1)),
            _ => self
                .selected
                .saturating_add_signed(delta)
                .min(self.entries.len() - 1),
        };
        self.selected = next;
        self.wheel_scrolled = false;
        if next == 0 {
            self.top = 0;
        }
    }
    pub(super) fn scroll(&mut self, delta: isize) {
        if let Some((_, top)) = &mut self.full_path {
            *top = top.saturating_add_signed(delta);
            return;
        }
        self.wheel_scrolled = true;
        self.top = self.top.saturating_add_signed(delta).min(self.max_top());
    }
    fn max_top(&self) -> usize {
        self.entries
            .last()
            .map_or(0, |e| e.lines.end.saturating_sub(1 + self.height))
    }
    pub(super) fn page(&self) -> isize {
        self.height.max(1) as isize
    }

    pub(super) fn paint(
        &mut self,
        mut area: Rect,
        buf: &mut Buffer,
        pointer: Option<Position>,
        focused: bool,
        notice: Option<&crate::sidebar_files::ListingNotice>,
    ) {
        self.running = false;
        self.hits.clear();
        self.footer.clear();
        self.height = 0;
        if area.is_empty() || chrome::body_row(area, area.y).is_empty() {
            return;
        }
        if let Some((path, top)) = &mut self.full_path {
            let footer = chrome::footer(area, focused, chrome::Mode::Path);
            self.footer = chrome::paint_footer(&mut area, buf, footer);
            self.height = chrome::file_path(area, buf, path, top);
            return;
        }
        let wide = chrome::body_row(area, area.y).width >= 58;
        let mut line = 4;
        for row in &mut self.entries {
            if row.header.is_some() {
                line += 3;
            }
            let subtitle = row.detail.is_some() && (!wide || matches!(row.choice, Choice::Chat(_)));
            row.lines = line..line + 1 + usize::from(subtitle);
            line = row.lines.end;
        }
        let waiting = !self.can_start && self.entries.len() == 1;
        let movement = !waiting && self.entries.len() > 1;
        let selected = self
            .entries
            .get(self.selected)
            .filter(|_| self.enabled(self.selected));
        let mut footer = chrome::footer(
            area,
            focused,
            chrome::Mode::Browse {
                choice: selected.map(|row| &row.choice),
                movement,
            },
        );
        let available = usize::from(area.height.saturating_sub(1 + footer.height()));
        self.height = available;
        self.top = self.top.min(self.max_top());
        if self.wheel_scrolled
            && selected.is_some_and(|row| {
                row.lines.end <= self.top + 1 || row.lines.start >= self.top + 1 + self.height
            })
        {
            footer = chrome::footer(
                area,
                focused,
                chrome::Mode::Browse {
                    choice: None,
                    movement,
                },
            );
        }
        self.footer = chrome::paint_footer(&mut area, buf, footer);
        self.height = usize::from(area.height.saturating_sub(1));
        // Hiding a row's action must not bring that same row back into view.
        if self.wheel_scrolled {
            if let Some(row) = selected.filter(|r| r.lines.start >= self.top + 1 + available) {
                self.height = self
                    .height
                    .min(row.lines.start.saturating_sub(self.top + 1));
                area.height = self.height as u16 + 1;
            }
            self.top = self.top.min(self.max_top());
        }
        if !self.wheel_scrolled && self.height > 0 {
            if let Some(row) = self.entries.get(self.selected) {
                let latest = row.lines.start - 1;
                let earliest = row.lines.end.saturating_sub(1 + self.height);
                if self.top != 0 || self.selected != 0 || earliest > 0 {
                    self.top = self
                        .top
                        .clamp(earliest.min(latest), latest)
                        .min(self.max_top());
                }
            }
        }
        chrome::header(area, buf, self.top, notice);
        if waiting {
            chrome::waiting(area, buf);
        } else {
            self.paint_rows(area, buf, pointer, focused, wide);
            chrome::arrows(area, buf, self.top > 0, self.top < self.max_top());
        }
    }

    fn paint_rows(
        &mut self,
        area: Rect,
        buf: &mut Buffer,
        pointer: Option<Position>,
        focused: bool,
        wide: bool,
    ) {
        let visible = 1 + self.top..1 + self.top + self.height;
        let rect = |line| chrome::body_row(area, area.y + (line - self.top) as u16);
        let width = usize::from(chrome::body_row(area, area.y).width.saturating_sub(1));
        for (i, entry) in self.entries.iter().enumerate() {
            if let Some(group) = &entry.header {
                let header = entry.lines.start - 2;
                if visible.contains(&header) {
                    Line::from(group.as_str())
                        .style(crate::style::workspace().secondary)
                        .render(rect(header), buf);
                }
            }
            let start = entry.lines.start.max(visible.start);
            let end = entry.lines.end.min(visible.end);
            if start >= end {
                continue;
            }
            let hit = Rect {
                height: (end - start) as u16,
                ..rect(start)
            };
            let enabled = self.enabled(i);
            let selected = enabled && i == self.selected;
            let palette = crate::style::workspace();
            let style = if !enabled {
                palette.secondary
            } else if selected && focused {
                selection_style().bold()
            } else if selected {
                palette.quiet.bold()
            } else if pointer.is_some_and(|p| hit.contains(p)) {
                palette.row_hover
            } else {
                Style::default()
            };
            if enabled {
                self.hits.push((i, hit));
            }
            self.running |= entry.running.is_some() && start == entry.lines.start && width >= 3;
            for y in start..end {
                let line = entry.line(
                    y == entry.lines.start,
                    wide,
                    width,
                    selected,
                    style,
                    self.opening,
                );
                let r = rect(y);
                buf.set_style(r, line.style);
                line.render(
                    Rect {
                        width: r.width.saturating_sub(1),
                        ..r
                    },
                    buf,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests;
