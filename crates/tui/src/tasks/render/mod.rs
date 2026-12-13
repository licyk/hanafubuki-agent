pub(super) mod details;
mod footer;
mod list;
mod output;

use hanafubuki_agent_client_types::{AgentWakePause, AgentWakeState};
use ratatui::{
    buffer::Buffer,
    crossterm::event::KeyCode,
    layout::{Constraint, Layout, Margin, Rect},
    style::Stylize,
    text::{Line, Span},
    widgets::{Clear, Paragraph, Widget, Wrap},
};

use super::{AgentTaskAction, Feedback, Screen, Section, Target, Tasks};
use crate::{line_truncation::truncate_line_with_ellipsis_if_overflow as clip, style};
use list::Row;

// The list needs a gutter, a readable name and a clock. Reserve enough
// detail columns for a command and its arguments to read together.
const LIST_MIN: u16 = 32;
const DETAILS_MIN: u16 = 38;
const DIVIDER: u16 = 3;

pub(super) fn fits(width: u16) -> bool {
    width >= LIST_MIN + DIVIDER + DETAILS_MIN
}

pub(super) fn inner(area: Rect) -> Rect {
    let margin = match area.width {
        0..=23 => 0,
        24..=49 => 1,
        _ => 2,
    };
    area.inner(Margin::new(margin, 0))
}

impl Tasks {
    #[cfg(test)]
    pub(super) fn render(&mut self, area: Rect, buf: &mut Buffer, now: u128) {
        self.prepare_frame(area, std::time::Instant::now(), None);
        self.render_frame(area, buf, now);
    }

    pub(crate) fn render_frame(&mut self, area: Rect, buf: &mut Buffer, now: u128) {
        self.screen = Screen::default();
        Clear.render(area, buf);
        if area.is_empty()
            || self.help.is_some()
            || self.output.is_some()
            || self.confirmation.is_some()
        {
            self.divider.bind(None);
        }
        if area.is_empty() {
            return;
        }
        let inner = inner(area);
        if self.help.is_some() {
            self.render_help(inner, buf);
            return;
        }
        if self.output.is_some() {
            self.render_output(inner, buf, now);
            self.render_confirmation(area, buf);
            return;
        }
        self.screen.split = self.len() > 0 && fits(inner.width);
        if !self.screen.split {
            self.divider.bind(None);
        }
        if self.screen.split || self.in_details {
            self.screen.links = self.links();
        }
        self.focus = self
            .focus
            .filter(|id| self.screen.links.iter().any(|(item, _)| item == id));
        let rows = self.rows(now);
        let footer = self.footer(inner);
        let notice = self.notice();
        let [title, tabs, rule, message, body, keys] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(u16::from(inner.height >= 14)),
            Constraint::Length(u16::from(notice.is_some())),
            Constraint::Min(1),
            Constraint::Length(footer.height()),
        ])
        .areas(inner);
        self.header(title, tabs, &rows, buf);
        if !rule.is_empty() {
            Line::from("─".repeat(usize::from(rule.width)))
                .style(style::table_separator_style())
                .render(rule, buf);
        }
        if let Some(notice) = notice {
            clip(notice, usize::from(message.width)).render(message, buf);
        }
        self.screen.body = body;
        self.paint_body(body, &rows, buf, now);
        if self.motion.output.closing() {
            let covered = self.motion.output.retire(body, buf);
            self.screen.uncover(covered);
        }
        self.screen.hits.extend(footer.paint(keys, buf));
        if self.leaving() {
            self.screen.hits.clear();
        }
        if self.confirmation.is_some() {
            self.render_confirmation(area, buf);
        }
    }

    fn paint_body(&mut self, body: Rect, rows: &[Row], buf: &mut Buffer, now: u128) {
        if self.screen.split {
            let split = self.task_split(body, rows);
            let frame = split.slide(self.motion.details.fraction());
            if self.motion.details.closing() {
                self.motion.details.retire(body, buf);
            } else {
                self.screen.details = split.right;
                self.render_details(buf, now);
                self.screen.details = self.motion.details.reveal(split.right, buf);
                self.motion.details.translate(&mut self.screen.hits);
            }
            self.screen.list = frame.left;
            self.render_list(rows, buf, now);
            self.divider
                .bind((self.confirmation.is_none() && !self.motion.moving()).then_some(split));
            crate::split_pane::paint_divider(frame.divider, buf, self.divider.dragging());
        } else if self.in_details {
            self.screen.details = body;
            self.render_details(buf, now);
            self.screen.details = self.motion.details.reveal(body, buf);
            self.motion.details.translate(&mut self.screen.hits);
        } else if self.motion.list.closing() {
            self.motion.list.retire(body, buf);
        } else {
            if rows.is_empty() {
                Paragraph::new(self.empty_message().dim())
                    .wrap(Wrap { trim: true })
                    .render(body, buf);
            } else {
                self.screen.list = body;
                self.render_list(rows, buf, now);
            }
            if self.motion.list.moving() {
                let visible = self.motion.list.reveal(body, buf);
                if !rows.is_empty() {
                    self.screen.list = visible;
                }
                self.motion.list.translate(&mut self.screen.hits);
            } else if !fits(body.width) {
                self.motion.list.reveal(body, buf);
            }
            if self.motion.details.closing() {
                let covered = self.motion.details.retire(body, buf);
                self.screen.uncover(covered);
            }
        }
    }

    fn task_split(&self, body: Rect, rows: &[Row]) -> crate::split_pane::Split {
        let preferred = rows
            .iter()
            .map(Row::preferred_width)
            .max()
            .unwrap_or_default();
        let min = LIST_MIN.max(body.width / 3);
        let max = (body.width - DETAILS_MIN - DIVIDER).min(body.width / 2);
        let width = preferred.clamp(usize::from(min), usize::from(max)) as u16;
        self.divider.split(
            body,
            crate::split_pane::Edge::Right,
            body.width - DIVIDER - width,
            DETAILS_MIN,
            LIST_MIN,
            DIVIDER,
        )
    }

    fn header(&mut self, title: Rect, tabs: Rect, rows: &[Row], buf: &mut Buffer) {
        let heading = match (self.view.is_some(), self.loading) {
            (true, true) => "Background tasks · Refreshing…",
            (false, true) => "Background tasks · Loading…",
            _ => "Background tasks",
        };
        Line::from(heading.bold()).render(title, buf);
        let counts = Row::summary(rows);
        if counts.len() + heading.len() + 2 <= usize::from(title.width) {
            Line::from(counts.dim()).right_aligned().render(title, buf);
        }
        let mut x = tabs.x;
        for (section, label, key) in [
            (Section::Agents, "Agents", KeyCode::Left),
            (Section::Terminals, "Terminals", KeyCode::Right),
        ] {
            let label = if let Some(view) = &self.view {
                let count = match section {
                    Section::Agents => view.tasks.agents.len(),
                    Section::Terminals => view.tasks.terminals.len(),
                };
                if tabs.width < 24 {
                    format!("{label} {count}")
                } else {
                    format!("{label} ({count})")
                }
            } else {
                label.to_owned()
            };
            let width = (label.len() as u16).min(tabs.right().saturating_sub(x));
            let rect = Rect::new(x, tabs.y, width, tabs.height);
            let span = Span::styled(label, style::section_tab_style(self.section == section));
            Line::from(span).render(rect, buf);
            if !rect.is_empty() {
                self.screen.hits.push((rect, Target::Key(key)));
            }
            x = x.saturating_add(width + 2);
        }
        if let Some(view) = &self.view {
            let wake = match view.tasks.wake {
                AgentWakeState::On => "Wake on",
                AgentWakeState::Off => "Wake off",
                AgentWakeState::Paused { .. } => return,
            };
            let mut text = wake.to_owned();
            if view.tasks.pending_wake_events > 0 {
                text.push_str(&format!(" · {} pending", view.tasks.pending_wake_events));
            }
            if text.len() <= usize::from(tabs.right().saturating_sub(x)) {
                Line::from(text.dim()).right_aligned().render(tabs, buf);
            }
        }
    }

    fn notice(&self) -> Option<Line<'static>> {
        if let Some(error) = self.error.as_ref() {
            return Some(Line::from(error.clone().red()));
        }
        if let Some(feedback) = &self.feedback {
            return Some(Line::from(match feedback {
                Feedback::Pending(_) => "Applying change…".dim(),
                Feedback::Failed(error) => error.clone().red(),
                Feedback::Success(message) => message.clone().green(),
            }));
        }
        match self.view.as_ref()?.tasks.wake {
            AgentWakeState::Paused { reason } => Some(Line::from(
                match reason {
                    AgentWakePause::PersonInterrupted => "Wakes paused · you interrupted",
                    AgentWakePause::RunawayBound => "Wakes paused · wake limit reached",
                }
                .yellow(),
            )),
            _ => None,
        }
    }

    fn render_confirmation(&mut self, area: Rect, buf: &mut Buffer) {
        if let Some(confirm) = &self.confirmation {
            let buttons = crate::confirmation::paint(
                area,
                buf,
                &confirm.question,
                &confirm.about,
                [
                    "No, keep running",
                    if matches!(confirm.action, AgentTaskAction::CloseAgent { .. }) {
                        "Yes, close"
                    } else {
                        "Yes, stop"
                    },
                ],
                confirm.accepted,
            );
            self.screen.hits.clear();
            self.screen.hits.extend(
                buttons
                    .into_iter()
                    .zip(['n', 'y'])
                    .filter(|(area, _)| !area.is_empty())
                    .map(|(rect, key)| (rect, Target::Key(KeyCode::Char(key)))),
            );
        }
    }
}

impl Screen {
    fn uncover(&mut self, covered: Rect) {
        let visible = Rect {
            width: covered.x.saturating_sub(self.body.x),
            ..self.body
        };
        self.list = self.list.intersection(visible);
        self.details = self.details.intersection(visible);
        self.hits.retain_mut(|(rect, _)| {
            if self.body.intersects(*rect) {
                *rect = rect.intersection(visible);
            }
            !rect.is_empty()
        });
    }
}
