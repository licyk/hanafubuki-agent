use super::*;
use hanafubuki_agent_foundation::terminal_text::render_plain_text;
use ratatui::{
    buffer::Buffer,
    style::Stylize,
    text::Line,
    widgets::{Paragraph, Widget},
};

#[derive(Default)]
pub(super) struct Inspector {
    pub(super) pending: Option<Pending<TrajectoryDetailRequest>>,
    pub(super) section: DetailSection,
    pub(super) scroll: usize,
    pub(super) next: Option<usize>,
    pub(super) error: Option<String>,
    pub(super) text: String,
    pub(super) truncated: bool,
    pub(super) lines: Vec<Line<'static>>,
    width: u16,
}

impl View {
    pub(super) fn inspect(&mut self, section: DetailSection, offset: usize) {
        let Some(entry) = self.selected_entry() else {
            return;
        };
        let query = TrajectoryDetailRequest {
            page: (*entry.page).clone(),
            key: entry.row.key,
            section,
            offset,
        };
        let id = Uuid::new_v4();
        let tx = self.client.events.clone();
        let backend = self.client.backend.clone();
        let request = query.clone();
        let abort = self
            .client
            .io
            .spawn(async move {
                let reply = backend.trajectory_detail(request).await;
                tx.send(AppEvent::Trajectory(Box::new(Event::Detail(id, reply))));
            })
            .abort_handle();
        if offset == 0 {
            self.detail = Some(Inspector::default());
        }
        let inspector = self.detail.get_or_insert_with(Inspector::default);
        inspector.pending = Some(Pending { id, abort, query });
        inspector.section = section;
        inspector.error = None;
    }

    pub(super) fn detail_received(
        &mut self,
        id: Uuid,
        result: Result<Option<TrajectoryDetail>, String>,
    ) {
        let Some(view) = self.detail.as_mut() else {
            return;
        };
        if view.pending.as_ref().is_none_or(|p| p.id != id) {
            return;
        }
        view.pending = None;
        match result {
            Ok(Some(detail)) => {
                view.next = detail.next_offset;
                view.truncated = detail.truncated;
                view.text
                    .push_str(&render_plain_text(detail.text.as_bytes()));
                view.width = 0;
            }
            Ok(None) => self.unavailable = true,
            Err(e) => view.error = Some(e),
        }
    }
}

impl Inspector {
    pub(super) fn render(&mut self, area: Rect, buf: &mut Buffer) {
        if area.is_empty() {
            return;
        }
        let heading = if let Some(error) = &self.error {
            render_plain_text(error.as_bytes()).red()
        } else if self.pending.is_some() {
            "Loading detail…".dim()
        } else {
            let suffix = if self.next.is_some() {
                " · Enter for more"
            } else if self.truncated {
                " · truncated by tool"
            } else {
                ""
            };
            format!("{:?}{suffix}", self.section)
                .fg(crate::style::accent_color())
                .bold()
        };
        heading.render(Rect { height: 1, ..area }, buf);
        if self.width != area.width {
            self.width = area.width;
            self.lines = crate::wrapping::word_wrap_lines(
                self.text.lines().map(Line::from),
                usize::from(area.width),
            );
        }
        let body = Rect {
            y: area.y + 1,
            height: area.height - 1,
            ..area
        };
        self.scroll = self
            .scroll
            .min(self.lines.len().saturating_sub(usize::from(body.height)));
        let lines: Vec<_> = self
            .lines
            .iter()
            .skip(self.scroll)
            .take(usize::from(body.height))
            .cloned()
            .collect();
        Paragraph::new(lines).render(body, buf);
    }
}
