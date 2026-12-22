// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! The command center on the screen (Codex's `agent_center/render.rs`,
//! `rows.rs` and `hints.rs`): its title and grouping, the filter tabs with
//! their counts, the search or rename being typed, the sessions under their
//! headings in the title, status and updated columns (the last two from 56
//! columns), the details pane beside them from 90 inner columns, and the keys or
//! the last notice; `?` shows every key in place of the list, and a
//! confirmation is drawn over it. A pinned session is under `Pinned`, an
//! unread one has a blue dot, and a hidden one (listed only by a search)
//! says so. Where the tabs and rows are drawn is kept for the mouse.

use std::collections::HashMap;

use hanafubuki_agent_session_types::AgentSessionSummary;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::{Constraint, Layout, Margin, Rect};
use ratatui::style::{Color, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Widget};

use super::details::{DETAILS_FROM, DETAILS_WIDTH};
use super::grouping::{self, HeadingKey};
use super::mouse::Target;
use super::status::{Filter, Group, Status};
use super::{AgentsCenter, Confirm, Mode, Row};
use crate::footer_hint::{Footer, Hint};
use crate::keymap::{self, Action};
use crate::text_formatting::{center_truncate_path, truncate_text};

/// The width from which the status and updated columns are shown.
const METADATA_FROM: u16 = 57;
const STATUS_WIDTH: u16 = 11;
const UPDATED_WIDTH: u16 = 9;
/// The marker, the status dot and their spaces.
const GUTTER: u16 = 4;

/// One line of the list.
enum Entry {
    Heading(usize),
    Row(usize),
    Context(usize),
    Gap,
}

impl AgentsCenter {
    /// Draws the center over `area`; `now` (milliseconds) dates the rows.
    pub(crate) fn render(&mut self, area: Rect, buf: &mut Buffer, now: u128) {
        Clear.render(area, buf);
        self.layout = super::ScreenLayout::default();
        let inset = if area.width >= 24 { 2 } else { 0 };
        let area = area.inner(Margin::new(inset, 0));
        let editing = u16::from(self.takes_text());
        let heading = u16::from(area.height >= 4 + editing);
        let show_tabs = u16::from(area.height >= 3 + editing);
        let rule = u16::from(area.height >= 8 + editing);
        let selected = self.selected_row();
        let available = area
            .height
            .saturating_sub(heading + show_tabs + rule + editing + 1);
        let hints = self.footer(area.width, available, selected.as_ref());
        let message = match &self.mode {
            Mode::Browse => self
                .notice
                .as_ref()
                .map(|msg| msg.clone().magenta())
                .or_else(|| self.error.as_ref().map(|err| err.clone().red())),
            _ => None,
        };
        let status = if message.is_some() && hints.height() < available {
            1
        } else {
            0
        };
        let [title, tabs, rule, edit, body, status, footer] = Layout::vertical([
            Constraint::Length(heading),
            Constraint::Length(show_tabs),
            Constraint::Length(rule),
            Constraint::Length(editing),
            Constraint::Min(1),
            Constraint::Length(status),
            Constraint::Length(hints.height()),
        ])
        .areas(area);
        self.render_title(title, buf);
        self.render_tabs(tabs, buf);
        Line::from("─".repeat(usize::from(rule.width)).dim()).render(rule, buf);
        let entry = self.edit_line();
        if entry.width() > usize::from(edit.width) {
            entry.right_aligned().render(edit, buf);
        } else {
            entry.render(edit, buf);
        }
        if let Some(message) = message {
            Line::from(message).render(status, buf);
        }
        let buttons = hints.paint(footer, buf);
        if self.mode == Mode::Help {
            self.layout.help = body;
            self.layout.controls = buttons;
            self.render_help(body, buf, body.width >= DETAILS_FROM && selected.is_some());
            self.divider.bind(None);
            return;
        }
        if body.width >= DETAILS_FROM && selected.is_some() {
            let split = self.divider.split(
                body,
                crate::split_pane::Edge::Right,
                DETAILS_WIDTH,
                30,
                46,
                3,
            );
            self.divider.bind(self.browsing().then_some(split));
            self.render_list(split.left, buf, now);
            crate::split_pane::paint_divider(split.divider, buf, self.divider.dragging());
            self.render_details(split.right, buf);
        } else {
            self.divider.bind(None);
            if self.child_selected.is_some() {
                self.render_details(body, buf);
            } else {
                self.render_list(body, buf, now);
            }
        }
        if let Mode::Confirm(confirm) = &self.mode {
            let buttons = render_confirm(confirm, area, buf);
            self.layout.controls = buttons
                .into_iter()
                .map(|(rect, choice)| {
                    (
                        rect,
                        Target::Confirm {
                            session: confirm.session_id,
                            delete: confirm.delete,
                            choice,
                        },
                    )
                })
                .collect();
        } else {
            if !self.browsing() {
                self.layout.controls.clear();
            }
            self.layout.controls.extend(buttons);
        }
    }

    fn render_title(&mut self, area: Rect, buf: &mut Buffer) {
        if area.is_empty() {
            return;
        }
        let title = "Agent command center";
        let mut end = area.right();
        let actions = self.browsing() && self.child_selected.is_none();
        let extension = crate::footer_hint::shortcut("e", "Extensions");
        if actions
            && !super::help::claimed(KeyCode::Char('e'))
            && usize::from(area.width) > title.len() + extension.width()
            && !crate::commands::directory::sidebar().is_empty()
        {
            let width = extension.width() as u16;
            let rect = Rect::new(end - width, area.y, width, 1);
            self.layout.controls.push((rect, Target::Extensions));
            extension.render(rect, buf);
            end = rect.x.saturating_sub(1);
        }
        let title = if title.len() <= usize::from(area.width) {
            title
        } else {
            "Agents"
        };
        title.bold().render(area, buf);
        let start = area.x.saturating_add(title.len() as u16 + 2);
        let available = usize::from(end.saturating_sub(start));
        let group = grouping::label(self.grouping);
        let key = actions
            .then(|| keymap::current().primary_label(Action::AgentsToggleGrouping))
            .flatten();
        let mut label = Line::from(group.dim());
        if let Some(key) = key {
            let mut action = Line::from(crate::key_hint::key_label_spans(&key));
            if label.width() + 2 + action.width() <= available {
                label.push_span("  ");
                label.spans.append(&mut action.spans);
            }
        }
        if label.width() + "Group: ".len() <= available {
            label.spans.insert(0, "Group: ".dim());
        }
        if label.width() <= available {
            let rect = Rect::new(start, area.y, label.width() as u16, 1);
            if actions {
                self.layout
                    .controls
                    .push((rect, Target::Grouping(self.grouping)));
            }
            label.render(rect, buf);
        }
    }

    /// The filters with their counts; where each is drawn is kept.
    fn render_tabs(&mut self, area: Rect, buf: &mut Buffer) {
        let labels = Filter::ALL.map(|filter| {
            let count = match filter {
                Filter::All => Some(self.count(None)),
                Filter::Group(group) => Some(self.count(Some(group))),
                Filter::Archived => None,
            };
            let label = match count.filter(|_| self.filter.lifecycle() == filter.lifecycle()) {
                Some(count) => format!(" {} {count} ", filter.label()),
                None => format!(" {} ", filter.label()),
            };
            (filter, Span::raw(label))
        });
        self.layout.controls.extend(
            crate::section_tabs::paint(area, buf, &labels, self.filter, 2)
                .into_iter()
                .map(|(rect, filter)| (rect, Target::Filter(filter))),
        );
    }

    fn edit_line(&self) -> Line<'static> {
        let (prompt, text) = match &self.mode {
            Mode::Search(query) => ("Search › ", query.clone()),
            Mode::Rename { title, .. } => ("Rename › ", title.clone()),
            _ => return Line::default(),
        };
        Line::from(vec![
            prompt.fg(crate::style::accent_color()).bold(),
            text.into(),
            " ".reversed(),
        ])
    }

    fn footer(&self, width: u16, height: u16, selected: Option<&Row>) -> Footer<Target> {
        let map = keymap::current();
        let back = |label: &str| Hint::key("esc", label, Some(Target::Back), 9);
        let enter = |label: &str, id| Hint::key("enter", label, Some(Target::Submit(id)), 8);
        if matches!(self.mode, Mode::Help) {
            return Footer::fit_keys(
                vec![
                    Hint::key("esc", "close help", Some(Target::Back), 9).grouped(),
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
                width,
                height,
            );
        }
        let mut hints = vec![];
        match &self.mode {
            Mode::Browse if self.child_selected.is_some() => {
                if let Some(child) = self.selected_child() {
                    hints.push(enter("open", child.session_id));
                    if super::runs(child) {
                        if let Some(key) = map.primary_label(Action::AgentsStop) {
                            hints.push(Hint::key(
                                &key,
                                "stop",
                                Some(Target::Stop(child.session_id)),
                                5,
                            ));
                        }
                    }
                }
                hints.push(back("back to the sessions"));
            }
            Mode::Browse => {
                if !super::help::claimed(KeyCode::Char('?')) {
                    hints.push(Hint::key("?", "help", Some(Target::Help), 6));
                }
                hints.push(back("back"));
                if let Some(row) = selected.filter(|_| !super::help::claimed(KeyCode::Enter)) {
                    let label = if self.filter == Filter::Archived {
                        "restore"
                    } else {
                        "open"
                    };
                    hints.push(enter(label, row.summary.session_id));
                }
                if !super::help::claimed(KeyCode::Tab) {
                    hints.push(Hint::key(
                        "tab",
                        "filter",
                        Some(Target::Filter(self.filter.step(true))),
                        3,
                    ));
                }
                if let Some(key) = map.primary_label(Action::AgentsNewTask) {
                    hints.push(Hint::key(&key, "new", Some(Target::New), 4));
                }
            }
            Mode::Search(_) => {
                if let Some(row) = selected {
                    hints.push(enter("open", row.summary.session_id));
                }
                hints.push(back("clear the search"));
            }
            Mode::Rename { session_id, title } => {
                if !title.trim().is_empty() {
                    hints.push(enter("rename", *session_id));
                }
                hints.push(back("cancel"));
            }
            Mode::Confirm(_) => {}
            Mode::Help => {}
        }
        Footer::fit(hints, width, height)
    }

    fn render_list(&mut self, area: Rect, buf: &mut Buffer, now: u128) {
        self.layout.list = area;
        let rows = self.rows();
        if rows.is_empty() {
            let empty = if !self.reads.loaded && self.error.is_none() {
                "Loading…"
            } else if self.error.is_some() {
                "The sessions were not read."
            } else if self.query().is_some() || self.filter != Filter::All {
                "No sessions match."
            } else {
                "No sessions yet."
            };
            Line::from(empty.italic().dim()).render(area, buf);
            return;
        }
        let [columns, list] = Layout::vertical([
            Constraint::Length(u16::from(area.height >= 3)),
            Constraint::Min(0),
        ])
        .areas(area);
        let (title, status, updated) = column_areas(columns);
        Line::from("Sessions".dim()).render(title, buf);
        Line::from("Status".dim()).render(status, buf);
        Line::from("Updated".dim())
            .right_aligned()
            .render(updated, buf);

        let entries = entries(&rows, list.width < METADATA_FROM && list.height > 1);
        let height = usize::from(list.height);
        self.view_rows = (height > 0).then_some(height);
        let selected = self.selected_index(&rows);
        let position = entries
            .iter()
            .position(|entry| matches!(entry, Entry::Row(index) if *index == selected))
            .unwrap_or(0);
        self.scroll_to(&entries, position, height);
        let totals = self.heading_totals();
        for (offset, entry) in entries
            .iter()
            .skip(self.scroll_top)
            .take(height)
            .enumerate()
        {
            let y = list.y + u16::try_from(offset).unwrap_or(0);
            let line = Rect::new(list.x, y, list.width, 1);
            match entry {
                Entry::Context(index) => {
                    let row = &rows[*index];
                    let branch = row.summary.branch.as_deref().unwrap_or("");
                    Line::from(format!("    {}  {branch}", row.status.label()).dim())
                        .render(line, buf);
                    self.layout
                        .controls
                        .push((line, Target::Row(row.summary.session_id)));
                }
                Entry::Gap => {}
                Entry::Heading(index) => {
                    let heading = &rows[*index].heading;
                    let count = rows.iter().filter(|row| row.heading == *heading).count();
                    let total = totals.get(&heading.key).copied().unwrap_or(count);
                    heading_line(
                        heading.key.clone(),
                        &heading.label,
                        count,
                        total,
                        line.width,
                    )
                    .render(line, buf);
                }
                Entry::Row(index) => {
                    let row = &rows[*index];
                    let shown = Some(row.summary.session_id) == self.current;
                    let marked = *index == selected && self.child_selected.is_none();
                    self.layout.running |= line.width >= 3 && row.status.group == Group::Working;
                    render_row(row, marked, shown, now, line, buf);
                    self.layout
                        .controls
                        .push((line, Target::Row(row.summary.session_id)));
                }
            }
        }
    }

    /// Scrolls so that the entry at `position` shows, with its heading
    /// when moving up onto the first row under one.
    fn scroll_to(&mut self, entries: &[Entry], position: usize, height: usize) {
        let mut top = self.scroll_top.min(entries.len().saturating_sub(height));
        if position < top {
            top = match position.checked_sub(1).map(|above| &entries[above]) {
                Some(Entry::Heading(_)) if height > 1 => position - 1,
                _ => position,
            };
        }
        if position >= top + height {
            top = position + 1 - height.max(1);
        }
        self.scroll_top = top;
    }

    /// How many loaded sessions each heading has, whatever the filter.
    fn heading_totals(&self) -> HashMap<HeadingKey, usize> {
        let mut totals = HashMap::new();
        for row in self.all_rows() {
            *totals.entry(row.heading.key).or_insert(0) += 1;
        }
        totals
    }

    /// How many loaded sessions `group` has (all of them for `None`).
    fn count(&self, group: Option<Group>) -> usize {
        self.all_rows()
            .iter()
            .filter(|row| group.is_none_or(|group| row.status.group == group))
            .count()
    }
}

/// The rows under their headings, a blank line between two headings.
fn entries(rows: &[Row], narrow: bool) -> Vec<Entry> {
    let mut entries = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        let first = index == 0 || rows[index - 1].heading != row.heading;
        if first {
            if index > 0 {
                entries.push(Entry::Gap);
            }
            entries.push(Entry::Heading(index));
        }
        entries.push(Entry::Row(index));
        if narrow {
            entries.push(Entry::Context(index));
        }
    }
    entries
}

fn heading_line(
    key: HeadingKey,
    label: &str,
    count: usize,
    total: usize,
    width: u16,
) -> Line<'static> {
    let count = if count == total {
        count.to_string()
    } else {
        format!("{count} of {total}")
    };
    let label = match key {
        HeadingKey::Path(_) => {
            let room = usize::from(width).saturating_sub(count.len() + 2).min(64);
            center_truncate_path(label, room)
        }
        _ => label.to_string(),
    };
    Line::from(format!("{label}  {count}").dim())
}

/// The title, status and updated columns of a line.
fn column_areas(line: Rect) -> (Rect, Rect, Rect) {
    let gutter = line.width.min(GUTTER);
    let metadata = if line.width >= METADATA_FROM {
        STATUS_WIDTH + 2 + UPDATED_WIDTH
    } else {
        0
    };
    let title = Rect::new(line.x + gutter, line.y, line.width - gutter - metadata, 1);
    if metadata == 0 {
        return (title, Rect::default(), Rect::default());
    }
    let status = Rect::new(title.right() + 2, line.y, STATUS_WIDTH, 1);
    let updated = Rect::new(line.right() - UPDATED_WIDTH, line.y, UPDATED_WIDTH, 1);
    (title, status, updated)
}

fn render_row(row: &Row, selected: bool, shown: bool, now: u128, line: Rect, buf: &mut Buffer) {
    let (title_area, status_area, updated_area) = column_areas(line);
    if selected {
        buf.set_style(line, crate::style::selection_style());
    }
    let marker = if selected { "›".bold() } else { " ".into() };
    let (label, mut dot, style) = status_look(row.status);
    // Codex's unread marker, on a session that asks nothing of you.
    if row.unread && matches!(row.status.group, Group::Ready | Group::Inactive) {
        dot = Span::styled("●", Style::new().fg(Color::Blue));
    }
    Line::from(vec![marker, " ".into(), dot, " ".into()]).render(line, buf);
    let suffix = match (shown, row.hidden) {
        (true, _) => " (shown)",
        (false, true) => " (hidden)",
        (false, false) => "",
    };
    let suffix = if row.pending_wake_events > 0 {
        format!("{suffix} · {} updates", row.pending_wake_events)
    } else {
        suffix.into()
    };
    let room = usize::from(title_area.width).saturating_sub(suffix.len());
    let mut title: Span<'static> = truncate_text(&title_of(&row.summary), room).into();
    if selected || row.unread {
        title = title.bold();
    }
    Line::from(vec![title, suffix.magenta()]).render(title_area, buf);
    Line::from(Span::styled(label, style)).render(status_area, buf);
    Line::from(ago(now, row.summary.updated_at).dim())
        .right_aligned()
        .render(updated_area, buf);
}

/// A status's label, its dot and its style.
pub(super) fn status_look(status: Status) -> (&'static str, Span<'static>, Style) {
    let style = match status.group {
        Group::NeedsYou => Style::new().red(),
        Group::Working => Style::new().green(),
        Group::Ready => Style::new().cyan(),
        Group::Inactive => Style::new().dim(),
    };
    let dot = match (status.error, status.group) {
        (true, _) => "!",
        (false, Group::Working) => {
            return (
                status.label(),
                crate::shimmer::running_dot(Color::Green),
                style,
            )
        }
        (false, Group::NeedsYou) => "●",
        (false, Group::Ready | Group::Inactive) => "○",
    };
    (status.label(), Span::styled(dot, style), style)
}

fn render_confirm(
    confirm: &Confirm,
    area: Rect,
    buf: &mut Buffer,
) -> crate::confirmation::Controls {
    let (question, about, label) = if confirm.delete {
        (
            format!("Permanently delete “{}”?", confirm.title),
            "Its history and its children's are deleted. This cannot be undone.",
            "Delete the session and its children",
        )
    } else {
        (
            format!("Archive “{}”?", confirm.title),
            "It and its children leave the list; the Archived tab and the resume picker \
             restore them.",
            "Archive the session and its children",
        )
    };
    crate::confirmation::paint(
        area,
        buf,
        &question,
        about,
        ["Cancel", label],
        confirm.accept,
    )
}

/// Every key of the center: the fixed ones, then the keymap's `agents`
/// actions as configured.
pub(super) fn title_of(summary: &AgentSessionSummary) -> String {
    summary
        .title
        .as_ref()
        .map_or_else(|| "(untitled)".to_string(), |title| title.value.clone())
}

/// How long ago `then` was, in its largest unit.
fn ago(now: u128, then: u128) -> String {
    let seconds = now.saturating_sub(then) / 1000;
    match seconds {
        0..=59 => "just now".to_string(),
        60..=3599 => format!("{}m ago", seconds / 60),
        3600..=86_399 => format!("{}h ago", seconds / 3600),
        _ => format!("{}d ago", seconds / 86_400),
    }
}
