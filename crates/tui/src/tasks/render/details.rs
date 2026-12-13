use ratatui::{
    buffer::Buffer, crossterm::event::KeyCode, layout::Rect, style::Stylize, text::Line,
    widgets::Widget,
};

use super::super::{
    status::{elapsed, Status},
    Section, Target, Tasks,
};
use crate::{style, wrapping::word_wrap_lines};

#[derive(Default)]
struct Details {
    lines: Vec<(Line<'static>, Option<Target>)>,
    width: usize,
}

impl Details {
    fn push(&mut self, line: impl Into<Line<'static>>) {
        self.lines.extend(
            word_wrap_lines([line.into()], self.width)
                .into_iter()
                .map(|line| (line, None)),
        );
    }

    fn link(&mut self, label: String, target: Target) {
        let line = Line::from(format!("› {label}").fg(style::accent_color()));
        self.lines.extend(
            word_wrap_lines([line], self.width)
                .into_iter()
                .map(|line| (line, Some(target))),
        );
    }

    fn heading(&mut self, label: &'static str) {
        self.lines.push((Line::default(), None));
        self.push(label.bold());
    }

    fn text(&mut self, text: &str) {
        for line in text.split('\n') {
            self.push(line.to_owned());
        }
    }
}

impl Tasks {
    pub(super) fn render_details(&mut self, buf: &mut Buffer, now: u128) {
        let area = self.screen.details;
        if area.is_empty() {
            return;
        }
        let Some(view) = &self.view else { return };
        let mut details = Details {
            width: usize::from(area.width),
            ..Default::default()
        };
        let selected = self.selected();
        match self.section {
            Section::Agents => {
                let Some(agent) = view.tasks.agents.get(selected) else {
                    return;
                };
                let extra = view.details.get(&agent.session_id);
                let role = extra.map_or("default", |d| d.role.as_str());
                let status = Status::from(agent.status);
                self.screen.active |= status.active();
                details.push(agent.title.clone().bold().fg(style::session_title_color()));
                details.push(format!("{role} · {}", agent.model));
                let effort = agent
                    .reasoning_effort
                    .as_ref()
                    .map_or("default", |e| e.as_str());
                details.push(format!("Provider {} · Reasoning {effort}", agent.provider_id).dim());
                if !self.screen.split {
                    let duration = agent
                        .state_since
                        .filter(|_| status.active())
                        .map(|start| format!(" · {}", elapsed(now.saturating_sub(start.into()))))
                        .unwrap_or_default();
                    details.push(Line::from(vec![
                        status.dot(now),
                        format!(" {}{duration}", status.label()).into(),
                    ]));
                }
                details.link("Open conversation".into(), Target::Key(KeyCode::Enter));
                details.heading("Task");
                details.text(
                    extra
                        .map(|d| d.task.as_str())
                        .filter(|s| !s.is_empty())
                        .unwrap_or("No assignment available."),
                );
                details.heading("Latest response");
                details.text(agent.last_answer.as_deref().unwrap_or("No answer yet."));
                let mut work = view
                    .tasks
                    .agents
                    .iter()
                    .filter(|child| child.parent_session_id == agent.session_id)
                    .map(|child| child.title.clone())
                    .chain(
                        view.tasks
                            .terminals
                            .iter()
                            .filter(|row| row.owner == agent.session_id)
                            .map(|row| {
                                format!(
                                    "#{}  {}",
                                    row.terminal.execution_id.value(),
                                    row.terminal.command
                                )
                            }),
                    )
                    .peekable();
                if work.peek().is_some() {
                    details.heading("Background work");
                    for title in work {
                        details.text(&title);
                    }
                }
            }
            Section::Terminals => {
                let Some(row) = view.tasks.terminals.get(selected) else {
                    return;
                };
                let t = &row.terminal;
                let status = Status::terminal(t);
                self.screen.active |= status.active();
                let title = format!("Terminal #{} · {}", t.execution_id.value(), status.label());
                details.push(title.fg(style::session_title_color()).bold());
                details.push(self.owner_title(row).to_owned().dim());
                if let Some(exit) = t.exit_code {
                    details.push(format!("Exit code {exit}"));
                }
                if !self.screen.split && status.active() {
                    details.push(elapsed(now.saturating_sub(t.created_at_ms)));
                }
                details.heading("Command");
                details.text(&t.command);
                details.heading("Working directory");
                details.text(&t.cwd);
                details.heading("Recent output");
                if t.recent_output.is_empty() {
                    details.push("No output yet.".dim());
                }
                for line in &t.recent_output {
                    details.text(line);
                }
                details.link("View output".into(), Target::Key(KeyCode::Enter));
            }
        }
        self.screen.detail_max = details.lines.len().saturating_sub(usize::from(area.height));
        self.detail_scroll = self.detail_scroll.min(self.screen.detail_max);
        for (y, (line, target)) in
            (area.y..area.bottom()).zip(details.lines.into_iter().skip(self.detail_scroll))
        {
            let rect = Rect::new(area.x, y, area.width, 1);
            if let Some(target) = target {
                let width = line.width().min(usize::from(area.width)) as u16;
                self.screen.hits.push((Rect { width, ..rect }, target));
            }
            line.render(rect, buf);
        }
    }
}
