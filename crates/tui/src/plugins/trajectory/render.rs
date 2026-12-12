use super::*;
use crate::footer_hint::{shortcut, HintLine};
use crate::style::{accent_color, selection_style, session_title_color};
use hanafubuki_agent_foundation::terminal_text::render_plain_text;
use ratatui::{
    buffer::Buffer,
    style::Stylize,
    text::{Line, Span},
    widgets::{Clear, Widget},
};

impl View {
    pub(crate) fn render(&mut self, area: Rect, buf: &mut Buffer) {
        Clear.render(area, buf);
        if self.refresh && self.loading.is_none() {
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
        self.header().render(Rect { height: 1, ..area }, buf);
        if area.height < 2 {
            return;
        }
        let body = Rect {
            y: area.y + 1,
            height: area.height - 2,
            ..area
        };
        let mut list = body;
        let mut detail = Rect::default();
        if self.detail.is_some() {
            if body.width < 90 {
                list = Rect::default();
                detail = body;
            } else {
                list.width = body.width * 2 / 5;
                detail = Rect {
                    x: list.right() + 2,
                    width: body.width - list.width - 2,
                    ..body
                };
            }
        }
        self.layout = Layout { list, detail };
        if !list.is_empty() {
            self.reveal();
            self.draw_rows(list, buf);
        }
        if let Some(inspector) = &mut self.detail {
            inspector.render(detail, buf);
        }
        let hints = if self.detail.is_some() {
            vec![
                shortcut("Esc", "back"),
                shortcut("Tab", "section"),
                shortcut("↑↓", "scroll"),
                shortcut("r", "reload"),
            ]
        } else {
            vec![
                shortcut("Esc", "close"),
                shortcut("↑↓", "select"),
                shortcut("Enter", "details"),
                shortcut("End", "follow"),
                shortcut("r", "reload"),
            ]
        };
        HintLine::new(hints, area.width).line.render(
            Rect {
                y: area.bottom() - 1,
                height: 1,
                ..area
            },
            buf,
        );
    }

    fn header(&self) -> Line<'static> {
        let mut line = Line::from(vec![
            "Trajectory".bold().fg(session_title_color()),
            format!("  {} entries", self.entries.len()).dim(),
        ]);
        if self.older.is_some() {
            line.push_span(" · earlier ↑".dim());
        }
        if self.follow {
            line.push_span(" · following".fg(accent_color()));
        }
        if self.items_only {
            line.push_span(" · items only".yellow());
        }
        if !self.recording {
            line.push_span(" · recording off".yellow());
        }
        if self.omitted {
            line.push_span(" · record too large".yellow());
        }
        if let Some(live) = &self.live {
            line.push_span(format!(" · {:?} · step {}", live.phase, live.step).fg(accent_color()));
        }
        if self.loading.is_some() {
            line.push_span(" · loading…".dim());
        }
        line
    }

    fn draw_rows(&self, area: Rect, buf: &mut Buffer) {
        if let Some(error) = &self.error {
            Line::from(render_plain_text(error.as_bytes()))
                .red()
                .render(area, buf);
            return;
        }
        if self.visible.is_empty() {
            let text = if self.loading.is_some() {
                "Loading trajectory…"
            } else {
                "No recorded entries."
            };
            Line::from(text).dim().render(area, buf);
            return;
        }
        for (offset, index) in self
            .visible
            .iter()
            .skip(self.top)
            .take(usize::from(area.height))
            .enumerate()
        {
            let Some(entry) = self.entries.get(*index) else {
                continue;
            };
            let selected = self.selected == self.top + offset;
            let rect = Rect {
                y: area.y + offset as u16,
                height: 1,
                ..area
            };
            let row = &entry.row;
            let mut line = Line::from(if selected { "› " } else { "  " });
            line.push_span(status(row));
            line.push_span(" ");
            let label = render_plain_text(row.label.as_bytes());
            line.push_span(if matches!(row.kind, RowKind::Turn | RowKind::Request) {
                label.bold().fg(accent_color())
            } else {
                Span::raw(label)
            });
            if let Some(sample) = row.request.as_deref() {
                line.push_span(format!("  {}", render_plain_text(sample.model.as_bytes())).dim());
                if let Some(input) = sample.input() {
                    let prefix = if sample.reported.is_none() { "≈" } else { "" };
                    line.push_span(format!("  {prefix}{input} in"));
                }
            }
            if let Some(ms) = row.elapsed_ms {
                line.push_span(format!("  {ms} ms").dim());
            }
            if !row.preview.is_empty() {
                line.push_span(format!("  {}", render_plain_text(row.preview.as_bytes())).dim());
            }
            line.render(rect, buf);
            if selected {
                buf.set_style(rect, selection_style());
            }
        }
    }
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
