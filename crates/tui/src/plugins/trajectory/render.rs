use super::*;
use crate::style::{accent_color, section_tab_style, selection_style, session_title_color};
use input::Action;
use ratatui::{
    buffer::Buffer,
    style::Stylize,
    text::{Line, Span},
    widgets::{Clear, Paragraph, Widget},
};

impl View {
    pub(crate) fn render(&mut self, area: Rect, buf: &mut Buffer) {
        Clear.render(area, buf);
        if self.refresh && self.loading.is_none() && self.search.is_none() && self.editing.is_none()
        {
            self.tail();
        }
        if area.is_empty() {
            return;
        }
        let pad = u16::from(area.width > 3);
        let area = Rect {
            x: area.x + pad,
            width: area.width - 2 * pad,
            ..area
        };
        self.layout = Layout::default();
        if self.help.is_some() {
            self.draw_help(area, buf);
        } else {
            self.draw_body(area, buf);
        }
        if area.height >= 2 {
            self.footer(Rect::new(area.x, area.bottom() - 1, area.width, 1), buf);
        }
    }

    fn draw_body(&mut self, area: Rect, buf: &mut Buffer) {
        let mut body = Rect {
            height: area.height.saturating_sub(1),
            ..area
        };
        self.tabs(take_line(&mut body), buf);
        if body.height >= 2 {
            self.header().render(take_line(&mut body), buf);
        }
        if body.height >= 2 {
            if let Some(message) = &self.notice {
                Line::from(summary::clean(message))
                    .fg(session_title_color())
                    .render(take_line(&mut body), buf);
            } else if let Some(search) = &self.search {
                let scope = if self.older.is_some() || self.loading.is_some() {
                    " · partial"
                } else if self.omitted {
                    " · omitted records"
                } else {
                    ""
                };
                let hits = search.hits.len();
                let noun = if hits == 1 { "match" } else { "matches" };
                let status = if search.seeking {
                    " · searching…"
                } else {
                    ""
                };
                Line::from(format!(
                    "/{}   {hits} {noun}{scope}{status}",
                    summary::clean(&search.text)
                ))
                .fg(accent_color())
                .render(take_line(&mut body), buf);
            }
        }
        if body.is_empty() {
            return;
        }
        self.draw_chart(&mut body, buf);
        let mut list = body;
        let mut detail = Rect::default();
        let inspecting = self.detail.is_some();
        let split = body.width >= 92;
        if inspecting || (self.tab != Tab::Trajectory && split) {
            if !split {
                list = Rect::default();
                detail = body;
            } else {
                list.width = body.width / 5 * 2;
                detail = Rect::new(
                    list.right() + 2,
                    body.y,
                    body.width - list.width - 2,
                    body.height,
                );
                for y in body.y..body.bottom() {
                    buf[(list.right(), y)]
                        .set_symbol("│")
                        .set_style(crate::style::table_separator_style());
                }
            }
        } else if list.height > 4 {
            if let Some(row) = self.selected_entry().map(|e| &e.row) {
                let rect = take_line(&mut list);
                summary::short(row).render(rect, buf);
                self.target(rect, Action::Detail(DetailSection::Overview), buf);
            }
        }
        self.layout.list = list;
        self.layout.detail = detail;
        if !list.is_empty() {
            self.reveal();
            self.draw_rows(list, buf);
        }
        if !detail.is_empty() {
            if inspecting {
                self.detail_tabs(take_line(&mut detail), buf);
                if let (Some(inspector), Some(raw)) =
                    (&mut self.detail, self.visible.get(self.selected))
                {
                    self.placement = inspector.render(detail, buf, &self.entries[*raw].row);
                }
            } else if let Some(entry) = self.selected_entry() {
                let summary = summary::overview(&entry.row, detail.width);
                Paragraph::new(summary).render(detail, buf);
                self.target(detail, Action::Detail(DetailSection::Overview), buf);
            }
        }
    }

    fn tabs(&mut self, mut area: Rect, buf: &mut Buffer) {
        if area.width >= 49 {
            "Trajectory"
                .bold()
                .fg(session_title_color())
                .render(area, buf);
            area.x += 13;
            area.width -= 13;
        }
        let short = area.width < 38;
        for (tab, long, small) in [
            (Tab::Trajectory, "Timeline", "List"),
            (Tab::Context, "Context", "Ctx"),
            (Tab::Compaction, "Compaction", "Fold"),
        ] {
            let title = if short { small } else { long };
            let label = format!(" {title} ");
            let rect = take_left(&mut area, label.len() as u16);
            Span::styled(label, section_tab_style(tab == self.tab)).render(rect, buf);
            self.target(rect, Action::Tab(tab), buf);
            take_left(&mut area, 1);
        }
    }

    fn detail_tabs(&mut self, mut area: Rect, buf: &mut Buffer) {
        let active = self.detail.as_ref().map(|v| v.section);
        let tabs = self.sections();
        let total: usize = tabs.iter().map(|(_, s)| s.len() + 3).sum();
        let start = if total > area.width as usize {
            tabs.iter()
                .position(|x| Some(x.0) == active)
                .unwrap_or_default()
        } else {
            0
        };
        for (section, name) in tabs.into_iter().skip(start) {
            if area.is_empty() {
                break;
            }
            let rect = take_left(&mut area, name.len() as u16 + 2);
            Span::styled(
                format!(" {name} "),
                section_tab_style(Some(section) == active),
            )
            .render(rect, buf);
            self.target(rect, Action::Detail(section), buf);
            take_left(&mut area, 1);
        }
    }

    fn header(&self) -> Line<'static> {
        let mut line = Line::default();
        if let Some(live) = &self.live {
            use hanafubuki_agent_session_types::AgentTurnPhase;
            let phase = match live.phase {
                _ if live.retrying => "Retrying",
                AgentTurnPhase::Sampling => "Sampling",
                AgentTurnPhase::RunningTools => "Running tools",
                AgentTurnPhase::WaitingForUserInput => "Waiting for input",
                _ => "Finishing",
            };
            line.push_span(format!("● {phase} · step {}  ", live.step).fg(accent_color()));
            if let Some(status) = self.stream {
                line.push_span(format!("{status}  ").fg(accent_color()));
            }
            if let Some(sample) = live.request.as_deref() {
                line.push_span(format!(
                    "{} in · {}  ",
                    summary::input(sample),
                    summary::clean(&sample.model)
                ));
            }
        }
        if !self.recording {
            line.push_span("Recording off  ".yellow());
        }
        if self.omitted {
            line.push_span("Large record omitted  ".yellow());
        }
        if self.items_only {
            line.push_span("Items only  ".yellow());
        }
        line.push_span(format!("{} loaded", self.entries.len()).dim());
        if self.older.is_some() {
            line.push_span(" · earlier ↑".dim());
        }
        if self.follow {
            line.push_span(" · following".fg(accent_color()));
        }
        if self.loading.is_some() {
            line.push_span(" · loading…".dim());
        }
        if self.tab != Tab::Trajectory {
            line.push_span(" · ≈ estimate · — not recorded".dim());
        }
        line
    }

    fn draw_rows(&self, area: Rect, buf: &mut Buffer) {
        if let Some(error) = &self.error {
            Line::from(summary::clean(error)).red().render(area, buf);
            return;
        }
        if self.visible.is_empty() {
            let message = if self.loading.is_some() {
                "Loading trajectory…"
            } else if self.older.is_some() {
                "No entries here. Scroll up to read earlier history."
            } else {
                match self.tab {
                    Tab::Trajectory => "No recorded entries.",
                    Tab::Context => "No requests recorded.",
                    Tab::Compaction => "No compactions recorded.",
                }
            };
            Line::from(message).dim().render(area, buf);
            return;
        }
        for (offset, &raw) in self
            .visible
            .iter()
            .skip(self.top)
            .take(usize::from(area.height))
            .enumerate()
        {
            let entry = &self.entries[raw];
            let selected = self.selected == self.top + offset;
            let rect = Rect {
                y: area.y + offset as u16,
                height: 1,
                ..area
            };
            let row = &entry.row;
            let mut line = Line::default();
            let hit = self
                .search
                .as_ref()
                .is_some_and(|s| s.hits.contains(&row.key));
            line.push_span(if hit {
                "• ".yellow()
            } else if selected {
                "› ".bold()
            } else {
                "  ".into()
            });
            if self.tab == Tab::Trajectory {
                if area.width > 32 {
                    line.push_span("  ".repeat(self.depth(raw)));
                }
                if entry.children {
                    line.push_span(if self.folded.contains(&row.key) {
                        "▸ ".dim()
                    } else {
                        "▾ ".dim()
                    });
                }
            }
            line.push_span(status(row));
            line.push_span(" ");
            if self.tab != Tab::Trajectory {
                if let Some(turn) = row.turn {
                    line.push_span(format!("{} · ", turn.value()).dim());
                }
                line.extend(summary::short(row).spans);
            } else {
                let label = summary::clean(&row.label);
                line.push_span(if matches!(row.kind, RowKind::Turn | RowKind::Request) {
                    label.bold().fg(accent_color())
                } else {
                    Span::raw(label)
                });
                if let Some(sample) = row.request.as_deref() {
                    if let Some(attempt) = sample.attempt {
                        line.push_span(format!(".{attempt}").dim());
                    }
                    line.push_span(format!("  {} in", summary::input(sample)));
                    if let Some(diff) = &row.difference {
                        if let Some(delta) = diff.reported {
                            line.push_span(format!("  {delta:+}"))
                        } else if let Some(delta) = diff.estimated {
                            line.push_span(format!("  ≈{delta:+}"))
                        }
                    }
                    if area.width >= 60 {
                        line.push_span(format!("  {}", summary::clean(&sample.model)).dim());
                    }
                }
                if let Some(ms) = row.elapsed_ms {
                    line.push_span(format!("  {}", summary::duration(ms)).dim());
                }
                if row.truncated {
                    line.push_span("  truncated".yellow());
                }
                if let Some(id) = row.terminal_id {
                    line.push_span(format!("  terminal {id}").dim());
                }
                if let Some(code) = row.terminal_exit_code {
                    let exit = format!("  exit {code}");
                    line.push_span(if code == 0 { exit.dim() } else { exit.red() });
                }
                if let Some(id) = row.child_session {
                    line.push_span(format!("  agent {id}").dim());
                }
                if !row.preview.is_empty() {
                    line.push_span(format!("  {}", summary::clean(&row.preview)).dim());
                }
            }
            line.render(rect, buf);
            if selected {
                buf.set_style(rect, selection_style());
            } else if self.timeline.contains(raw) || self.pointer.is_some_and(|p| rect.contains(p))
            {
                buf.set_style(rect, crate::style::user_message_style().bold());
            }
        }
    }
}

pub(super) fn take_line(area: &mut Rect) -> Rect {
    let line = Rect {
        height: area.height.min(1),
        ..*area
    };
    area.y += line.height;
    area.height -= line.height;
    line
}
fn take_left(area: &mut Rect, width: u16) -> Rect {
    let rect = Rect {
        width: area.width.min(width),
        ..*area
    };
    area.x += rect.width;
    area.width -= rect.width;
    rect
}

fn status(row: &TrajectoryRow) -> Span<'static> {
    match row.status {
        Some(RowStatus::Completed) => "✓".green(),
        Some(RowStatus::Failed) => "×".red(),
        Some(RowStatus::Rejected) => "⊘".red(),
        Some(RowStatus::Cancelled | RowStatus::Interrupted) => "■".yellow(),
        Some(RowStatus::Incomplete) => "…".yellow(),
        Some(RowStatus::Waiting) => "◷".yellow(),
        Some(RowStatus::Running) => "●".fg(accent_color()),
        Some(RowStatus::Retrying) => "↻".yellow(),
        _ => match row.kind {
            RowKind::Turn => "◆".bold(),
            RowKind::User | RowKind::Steering => "›".bold(),
            _ => "·".dim(),
        },
    }
}
