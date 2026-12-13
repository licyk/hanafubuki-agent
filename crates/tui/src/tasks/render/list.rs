use hanafubuki_agent_client_types::{AgentSubagentState, AgentWakeState};
use ratatui::{buffer::Buffer, layout::Rect, style::Stylize, text::Line, widgets::Widget};
use unicode_width::UnicodeWidthStr;

use super::super::{
    status::{elapsed, Status},
    Section, Target, Tasks,
};
use crate::{line_truncation::truncate_line_with_ellipsis_if_overflow as clip, style};

pub(super) struct Row {
    name: String,
    indent: usize,
    status: Status,
    info: String,
    clock: String,
}

impl Tasks {
    pub(super) fn rows(&self, now: u128) -> Vec<Row> {
        let Some(view) = &self.view else {
            return Vec::new();
        };
        match self.section {
            Section::Agents => view
                .tasks
                .agents
                .iter()
                .map(|agent| {
                    let status = Status::from(agent.status);
                    let mut info = status.label().to_owned();
                    if agent.status == AgentSubagentState::Waiting {
                        if let Some(detail) = view.details.get(&agent.session_id) {
                            let mut work = Vec::new();
                            for (count, unit) in [
                                (detail.work.agents, "agent"),
                                (detail.work.terminals, "terminal"),
                            ] {
                                if count != 0 {
                                    work.push(format!(
                                        "{count} {unit}{}",
                                        if count == 1 { "" } else { "s" }
                                    ));
                                }
                            }
                            if !work.is_empty() {
                                info.push_str(&format!(" for {}", work.join(" · ")));
                            }
                        }
                    }
                    Row {
                        name: agent.title.lines().next().unwrap_or_default().to_owned(),
                        indent: agent.depth.saturating_sub(1).saturating_mul(2),
                        status,
                        info,
                        clock: agent
                            .state_since
                            .filter(|_| status.active())
                            .map(|start| elapsed(now.saturating_sub(start.into())))
                            .unwrap_or_default(),
                    }
                })
                .collect(),
            Section::Terminals => view
                .tasks
                .terminals
                .iter()
                .map(|row| {
                    let terminal = &row.terminal;
                    let status = Status::terminal(terminal);
                    Row {
                        name: format!(
                            "#{}  {}",
                            terminal.execution_id.value(),
                            terminal
                                .command
                                .split_whitespace()
                                .collect::<Vec<_>>()
                                .join(" ")
                        ),
                        indent: 0,
                        status,
                        info: format!("{} · {}", status.label(), self.owner_title(row)),
                        clock: if status.active() {
                            elapsed(now.saturating_sub(terminal.created_at_ms))
                        } else {
                            String::new()
                        },
                    }
                })
                .collect(),
        }
    }

    pub(super) fn render_list(&mut self, rows: &[Row], buf: &mut Buffer, now: u128) {
        let area = self.screen.list;
        if area.is_empty() {
            return;
        }
        let per_row = if area.height >= 2 { 2 } else { 1 };
        let capacity = usize::from(area.height / per_row);
        let cursor = match self.section {
            Section::Agents => &mut self.agents,
            Section::Terminals => &mut self.terminals,
        };
        cursor.first = cursor
            .first
            .min(cursor.index)
            .min(rows.len().saturating_sub(capacity))
            .max((cursor.index + 1).saturating_sub(capacity));
        for (i, row) in rows.iter().enumerate().skip(cursor.first).take(capacity) {
            let y = area.y + (i - cursor.first) as u16 * per_row;
            let rect = Rect::new(area.x, y, area.width, per_row);
            row.paint(rect, buf, now, i == cursor.index);
            self.screen.hits.push((rect, Target::Row(i)));
            self.screen.active |= row.status.active();
        }
    }

    pub(super) fn empty_message(&self) -> &'static str {
        let Some(view) = &self.view else {
            return if self.error.is_some() {
                "Could not load background tasks."
            } else {
                "Loading background tasks…"
            };
        };
        if view.tasks.terminals.is_empty() && view.tasks.agents.is_empty() {
            if matches!(view.tasks.wake, AgentWakeState::Paused { .. }) {
                return "No background tasks. Wakes are paused.";
            }
            return "No background tasks in this conversation.";
        }
        match self.section {
            Section::Agents => "No agents. Switch to Terminals to see background commands.",
            Section::Terminals => "No terminals. Switch to Agents to see sub-agents.",
        }
    }
}

impl Row {
    pub(super) fn preferred_width(&self) -> usize {
        let name = self.name.width() + self.clock.len() + 6;
        self.indent.saturating_add(name.max(self.info.width() + 4))
    }

    pub(super) fn summary(rows: &[Self]) -> String {
        let mut counts = [0usize; 6];
        for row in rows {
            counts[match row.status {
                Status::Starting | Status::Running => 0,
                Status::Waiting => 1,
                Status::Idle => 2,
                Status::Failed => 3,
                Status::Closed => 4,
                Status::Cleanup => 5,
            }] += 1;
        }
        counts
            .into_iter()
            .zip([
                "running",
                "waiting",
                "idle",
                "failed",
                "closed",
                "cleanup required",
            ])
            .filter(|(count, _)| *count > 0)
            .map(|(count, status)| format!("{count} {status}"))
            .collect::<Vec<_>>()
            .join(" · ")
    }

    fn paint(&self, area: Rect, buf: &mut Buffer, now: u128, selected: bool) {
        let width = usize::from(area.width);
        let clock = if width >= self.clock.len() + 10 {
            self.clock.as_str()
        } else {
            ""
        };
        let available = width.saturating_sub(clock.len() + usize::from(!clock.is_empty()));
        let indent = self.indent.min(available.saturating_sub(15));
        let tree = if indent >= 2 {
            format!("{}└ ", " ".repeat(indent - 2))
        } else {
            String::new()
        };
        let accent = style::accent_color();
        let marker = if selected {
            "› ".fg(accent).bold()
        } else {
            "  ".into()
        };
        let name = if selected {
            self.name.clone().fg(accent).bold()
        } else if self.status == Status::Closed {
            self.name.clone().dim()
        } else {
            self.name.clone().into()
        };
        let heading = Line::from(vec![
            marker,
            tree.dim(),
            self.status.dot(now),
            " ".into(),
            name,
        ]);
        let line = Rect { height: 1, ..area };
        clip(heading, available).render(line, buf);
        if !clock.is_empty() {
            Line::from(clock.dim()).right_aligned().render(line, buf);
        }
        if area.height > 1 {
            let info = format!("{}{}", " ".repeat(4 + indent), self.info);
            let line = if self.status == Status::Failed {
                info.red()
            } else if self.status == Status::Cleanup {
                info.yellow()
            } else {
                info.dim()
            };
            clip(line.into(), width).render(
                Rect {
                    y: area.y + 1,
                    height: 1,
                    ..area
                },
                buf,
            );
        }
    }
}
