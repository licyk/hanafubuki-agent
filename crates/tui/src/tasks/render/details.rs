use ratatui::{buffer::Buffer, layout::Rect, style::Stylize, text::Line, widgets::Widget};

use super::super::{
    status::{elapsed, Status},
    Section, Target, Tasks,
};
use crate::{render::line_utils::line_to_static, style, wrapping::word_wrap_line_with_source};

struct Row {
    line: Line<'static>,
    target: Option<Target>,
    source: (usize, usize),
}

#[derive(Default)]
pub(in crate::tasks) struct Details {
    lines: Vec<Row>,
    width: usize,
    split: bool,
    active: bool,
    logical: usize,
    anchor: Option<(usize, (usize, usize))>,
}

impl Details {
    pub(in crate::tasks) fn invalidate(&mut self) {
        self.width = 0;
    }

    fn push(&mut self, line: impl Into<Line<'static>>) {
        self.wrap(line.into(), None);
    }

    fn link(&mut self, label: String, target: Target) {
        let line = Line::from(format!("› {label}").fg(style::accent_color()));
        self.wrap(line, Some(target));
    }

    fn wrap(&mut self, line: Line<'static>, target: Option<Target>) {
        for wrapped in word_wrap_line_with_source(&line, self.width) {
            self.lines.push(Row {
                line: line_to_static(&wrapped.line),
                target,
                source: (self.logical, wrapped.range.start),
            });
        }
        self.logical += 1;
    }

    fn heading(&mut self, label: &'static str) {
        self.push(Line::default());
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
        let width = usize::from(area.width);
        let mut layout = self.detail_layout.take();
        let changed = layout
            .as_ref()
            .is_none_or(|d| d.width != width || d.split != self.screen.split);
        if changed
            || layout
                .as_ref()
                .is_some_and(|d| !d.split && d.active && !self.motion.details.moving())
        {
            let Some(mut next) = self.detail_lines(width, now) else {
                return;
            };
            if changed {
                if let Some(old) = layout {
                    // Keep the original byte even over a series of drag frames.
                    if let Some(source) = old
                        .anchor
                        .filter(|(index, _)| *index == self.detail_scroll)
                        .map(|(_, source)| source)
                        .or_else(|| old.lines.get(self.detail_scroll).map(|row| row.source))
                    {
                        self.detail_scroll = next
                            .lines
                            .partition_point(|row| row.source <= source)
                            .saturating_sub(1);
                        next.anchor = Some((self.detail_scroll, source));
                    }
                }
            }
            layout = Some(next);
        }
        let Some(details) = layout else { return };
        self.screen.active |= details.active;
        self.paint_details(&details, area, buf);
        self.detail_layout = Some(details);
    }

    fn detail_lines(&self, width: usize, now: u128) -> Option<Details> {
        let view = self.view.as_ref()?;
        let mut details = Details {
            width,
            split: self.screen.split,
            ..Default::default()
        };
        let selected = self.selected();
        match self.section {
            Section::Agents => {
                let agent = view.tasks.agents.get(selected)?;
                let extra = view.details.get(&agent.session_id);
                let role = extra.map_or("default", |d| d.role.as_str());
                let status = Status::from(agent.status);
                details.active = status.active();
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
                } else {
                    details.logical += 1;
                }
                details.link("Open conversation".into(), Target::Primary);
                details.heading("Task");
                details.text(
                    extra
                        .map(|d| d.task.as_str())
                        .filter(|s| !s.is_empty())
                        .unwrap_or("No assignment available."),
                );
                details.heading("Latest response");
                details.text(agent.last_answer.as_deref().unwrap_or("No answer yet."));
                if !self.screen.links.is_empty() {
                    details.heading("Background work");
                    for (id, label) in &self.screen.links {
                        details.link(label.clone(), Target::Related(*id));
                    }
                }
            }
            Section::Terminals => {
                let row = view.tasks.terminals.get(selected)?;
                let t = &row.terminal;
                let status = Status::terminal(t);
                details.active = status.active();
                let title = format!("Terminal #{} · {}", t.execution_id.value(), status.label());
                details.push(title.fg(style::session_title_color()).bold());
                if let Some((id, title)) = self.screen.links.first() {
                    details.link(title.clone(), Target::Related(*id));
                } else {
                    details.push(self.owner_title(row).to_owned().dim());
                }
                if let Some(exit) = t.exit_code {
                    details.push(format!("Exit code {exit}"));
                }
                if !self.screen.split && status.active() {
                    details.push(elapsed(now.saturating_sub(t.created_at_ms)));
                } else {
                    details.logical += 1;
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
                details.link("View output".into(), Target::Primary);
            }
        }
        Some(details)
    }

    fn paint_details(&mut self, details: &Details, area: Rect, buf: &mut Buffer) {
        self.screen.detail_max = details.lines.len().saturating_sub(usize::from(area.height));
        if let Some(id) = self.focus {
            if let Some(at) = details
                .lines
                .iter()
                .position(|row| row.target == Some(Target::Related(id)))
            {
                self.detail_scroll = self
                    .detail_scroll
                    .min(at)
                    .max((at + 1).saturating_sub(usize::from(area.height)));
            }
        }
        self.detail_scroll = self.detail_scroll.min(self.screen.detail_max);
        for (y, row) in (area.y..area.bottom()).zip(details.lines.iter().skip(self.detail_scroll)) {
            let line = &row.line;
            let target = row.target;
            let rect = Rect::new(area.x, y, area.width, 1);
            if let Some(target) = target {
                let width = line.width().min(usize::from(area.width)) as u16;
                self.screen.hits.push((Rect { width, ..rect }, target));
            }
            if self
                .focus
                .is_some_and(|id| target == Some(Target::Related(id)))
            {
                line.clone().bold().underlined().render(rect, buf);
            } else {
                line.render(rect, buf);
            }
        }
    }
}
