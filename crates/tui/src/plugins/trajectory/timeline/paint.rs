use super::*;
use crate::style::{accent_color, selection_style, session_title_color};
use ratatui::{
    buffer::Buffer,
    crossterm::event::KeyCode,
    style::{Style, Stylize},
    text::Line,
    widgets::Widget,
};

impl View {
    pub(in crate::plugins::trajectory) fn draw_chart(&mut self, body: &mut Rect, buf: &mut Buffer) {
        // Keep the chart anchored as the footer switches between list and
        // inspector actions. It needs its title, three lanes and readable rows.
        if body.width < 48
            || body.height < 6
            || self.last_frame.is_none_or(|(area, _)| area.height < 15)
        {
            self.timeline.plot = Rect::default();
            return;
        }
        let top = render::take_line(body);
        let plot = Rect::new(body.x + 8, body.y, body.width - 8, 3);
        let current = self.visible.get(self.selected).copied();
        let timeline = &mut self.timeline;
        if timeline.plot != plot {
            timeline.project(plot);
        }
        let hover = self.pointer.and_then(|p| timeline.hit(p));
        let mode = match timeline.mode {
            Mode::Sequence => "Order",
            Mode::Real => "Clock",
            Mode::Active => "Active",
        };
        let mut title = Line::from(format!("{mode:<8}").fg(session_title_color()).bold());
        if let Some(range) = &timeline.range {
            title.push_span(if range.extending {
                "Selecting  ".bold()
            } else {
                "Range  ".bold()
            });
            title.push_span(range.summary.clone());
        } else if timeline.spans.is_empty() {
            title.push_span("No timestamps · m for another scale".dim());
        } else {
            if timeline.window.is_some() {
                title.push_span("Zoomed · ".fg(accent_color()));
            }
            if let Some(raw) = hover.or(current) {
                if let Some(item) = self.entries.get(raw) {
                    let row = &item.row;
                    if let Some(start) = row.started_ms {
                        title.push_span(summary::clock(start).dim());
                        title.push_span("  ");
                    }
                    title.push_span(summary::clean(&row.label).bold());
                    if let Some(time) = summary::elapsed(row) {
                        title.push_span(format!("  {time}").fg(accent_color()));
                    }
                } else {
                    title.push_span("Live request".fg(accent_color()));
                }
            }
        }
        title.render(top, buf);
        for (lane, label) in ["Input", "Model", "Tools"].into_iter().enumerate() {
            let line = render::take_line(body);
            label.dim().render(line, buf);
            let width = usize::from(plot.width);
            for column in 0..width {
                let raw = timeline.cells[lane * width + column];
                let cell = &mut buf[(plot.x + column as u16, line.y)];
                let Some(raw) = raw else {
                    cell.set_symbol("·")
                        .set_style(crate::style::table_separator_style());
                    continue;
                };
                let entry = self.entries.get(raw);
                let outcome = match entry.and_then(|e| display_status(&e.row)) {
                    Some(RowStatus::Failed | RowStatus::Rejected) => {
                        Some(("×", Style::default().red()))
                    }
                    Some(RowStatus::Cancelled | RowStatus::Interrupted) => {
                        Some(("■", Style::default().yellow()))
                    }
                    _ => None,
                };
                let style = if hover == Some(raw) || current == Some(raw) {
                    selection_style().bold()
                } else if timeline.contains(raw) {
                    Style::default().reversed()
                } else if let Some((_, style)) = outcome {
                    style
                } else {
                    match lane {
                        0 => Style::default().fg(session_title_color()),
                        1 => Style::default().fg(accent_color()),
                        _ => Style::default().green(),
                    }
                };
                cell.set_style(style);
                cell.set_symbol(if let Some((symbol, _)) = outcome {
                    symbol
                } else if entry.is_none() {
                    "◇"
                } else if timeline.mode != Mode::Sequence
                    && entry.is_some_and(|e| e.row.elapsed_ms.is_none())
                {
                    "•"
                } else {
                    "━"
                });
            }
        }
        self.layout.targets.push((
            Rect {
                width: mode.len() as u16,
                ..top
            },
            input::Action::Key(KeyCode::Char('m')),
        ));
    }
}

impl Timeline {
    fn project(&mut self, plot: Rect) {
        self.plot = plot;
        let width = usize::from(plot.width);
        self.cells.clear();
        self.cells.resize(width * 3, None);
        let domain = self.domain();
        let span = domain.end.saturating_sub(domain.start);
        let column = |time: u64| {
            scale(
                time.saturating_sub(domain.start),
                u64::from(plot.width),
                span,
            )
            .min(u64::from(plot.width - 1)) as usize
        };
        for mark in self.spans.iter().take_while(|s| s.start < domain.end) {
            if mark.end < domain.start {
                continue;
            }
            let start = column(mark.start);
            let end = if self.mode == Mode::Sequence {
                column(mark.start.saturating_add(1))
                    .saturating_sub(1)
                    .max(start)
            } else {
                column(mark.end)
            };
            let base = width * mark.lane;
            self.cells[base + start..=base + end].fill(Some(mark.raw));
        }
    }
}
