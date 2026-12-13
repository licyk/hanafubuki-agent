use super::*;
use crate::history_cell::{new_tool_call, HistoryCell, ToolCallCell};
use crate::sidebar_files::{DocumentContent, ImagePlacement, ImagePreview};
use base64::{engine::general_purpose::STANDARD, Engine};

pub(crate) struct Reply {
    detail: TrajectoryDetail,
    image: Option<(String, ImagePreview)>,
}

impl Reply {
    async fn prepare(mut detail: TrajectoryDetail) -> Result<Box<Self>, String> {
        let image = if let Some(url) = detail.image.take() {
            let decoded = tokio::task::spawn_blocking(move || {
                let (_, encoded) = url.split_once(',').ok_or("Missing image data")?;
                let bytes = STANDARD.decode(encoded).map_err(|e| e.to_string())?;
                match DocumentContent::decode(bytes, std::path::Path::new("attachment"))? {
                    DocumentContent::Image { pixels, label } => {
                        Ok::<_, String>((label, ImagePreview::new(pixels)))
                    }
                    _ => Err("This attachment has no image preview".into()),
                }
            })
            .await
            .map_err(|e| e.to_string())??;
            Some(decoded)
        } else {
            None
        };
        Ok(Box::new(Self { detail, image }))
    }
}

use hanafubuki_agent_foundation::terminal_text::render_plain_text;
use ratatui::{buffer::Buffer, style::Stylize, text::Line, widgets::Widget};

#[derive(Default)]
pub(super) struct Inspector {
    pub(super) pending: Option<Pending<TrajectoryDetailRequest>>,
    pub(super) section: DetailSection,
    scroll: usize,
    reading: Option<usize>,
    pub(super) viewport: usize,
    pub(super) next: Option<usize>,
    pub(super) error: Option<String>,
    pub(super) text: String,
    pub(super) truncated: bool,
    lines: Vec<Line<'static>>,
    width: u16,
    tool: Option<ToolCallCell>,
    image: Option<(String, ImagePreview)>,
}

impl View {
    pub(super) fn sections(&self) -> Vec<(DetailSection, String)> {
        let mut sections = vec![(DetailSection::Overview, "Overview".into())];
        if let Some(entry) = self.selected_entry() {
            let row = &entry.row;
            if !matches!(
                row.kind,
                RowKind::Request | RowKind::Turn | RowKind::TurnEnd
            ) {
                if !matches!(
                    row.kind,
                    RowKind::Assistant | RowKind::Reasoning | RowKind::Compaction
                ) {
                    sections.push((DetailSection::Input, "Input".into()));
                }
                if matches!(
                    row.kind,
                    RowKind::Assistant
                        | RowKind::Reasoning
                        | RowKind::Tool
                        | RowKind::Result
                        | RowKind::Shell
                        | RowKind::Compaction
                ) {
                    sections.push((DetailSection::Output, "Output".into()));
                }
            }
            if matches!(
                row.kind,
                RowKind::Request
                    | RowKind::Compaction
                    | RowKind::Prompt
                    | RowKind::Skill
                    | RowKind::World
            ) {
                sections.push((DetailSection::Changes, "Changes".into()));
            }
            for index in 0..row.images.len() {
                sections.push((DetailSection::Image(index), format!("Image {}", index + 1)));
            }
        }
        sections
    }

    pub(super) fn inspect(&mut self, section: DetailSection, offset: usize) {
        self.follow = false;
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
                let reply = match backend.trajectory_detail(request).await {
                    Ok(Some(detail)) => Reply::prepare(detail).await.map(Some),
                    Ok(None) => Ok(None),
                    Err(error) => Err(error),
                };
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

    pub(super) fn detail_received(&mut self, id: Uuid, result: Result<Option<Box<Reply>>, String>) {
        let Some(&raw) = self.visible.get(self.selected) else {
            return;
        };
        let row = &self.entries[raw].row;
        let Some(view) = self.detail.as_mut() else {
            return;
        };
        if view.pending.as_ref().is_none_or(|p| p.id != id) {
            return;
        }
        view.pending = None;
        match result {
            Ok(Some(reply)) => {
                let Reply { detail, image } = *reply;
                if row.key != detail.key {
                    return;
                }
                view.image = image;
                if let Some(shown) = detail.display.filter(|s| s.display.is_some()) {
                    let name = self.entries[raw]
                        .parent
                        .filter(|_| row.kind == RowKind::Result)
                        .map(|p| &self.entries[p].row.label)
                        .unwrap_or(&row.label);
                    let id = row.call_id.clone().unwrap_or_default();
                    let mut tool = new_tool_call(id.clone(), name.clone(), shown.subject.clone());
                    tool.complete(
                        &id,
                        matches!(
                            display_status(row),
                            Some(
                                RowStatus::Failed
                                    | RowStatus::Rejected
                                    | RowStatus::Interrupted
                                    | RowStatus::Cancelled
                            )
                        ),
                    );
                    tool.show(&id, shown);
                    view.tool = Some(tool);
                }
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
    pub(super) fn scroll_to(&mut self, row: usize) {
        self.scroll = row;
        self.reading = None;
    }

    pub(super) fn scroll_by(&mut self, delta: isize) {
        self.scroll_to(self.scroll.saturating_add_signed(delta));
    }

    pub(super) fn copy_text<'a>(&'a self, row: &TrajectoryRow) -> std::borrow::Cow<'a, str> {
        if self.section != DetailSection::Overview {
            return std::borrow::Cow::Borrowed(&self.text);
        }
        let mut lines: Vec<_> = summary::overview(row, self.width)
            .into_iter()
            .map(|line| line.to_string())
            .collect();
        let body = self
            .text
            .strip_prefix(&row.label)
            .unwrap_or(&self.text)
            .trim_start_matches('\n');
        if !body.is_empty() {
            lines.push(String::new());
            lines.push(body.to_owned());
        }
        std::borrow::Cow::Owned(lines.join("\n"))
    }

    pub(super) fn render(
        &mut self,
        mut body: Rect,
        buf: &mut Buffer,
        row: &TrajectoryRow,
    ) -> Option<ImagePlacement> {
        if body.is_empty() {
            return None;
        }
        if let Some((label, preview)) = &mut self.image {
            Line::from(label.as_str())
                .dim()
                .render(render::take_line(&mut body), buf);
            return preview.paint(body, buf);
        }
        let status = if let Some(error) = &self.error {
            Some(summary::clean(error).red())
        } else if self.pending.is_some() {
            Some("Loading detail…".dim())
        } else if self.next.is_some() {
            Some("Partial text · Enter for more".fg(crate::style::accent_color()))
        } else if self.truncated {
            Some("Output truncated by tool".yellow())
        } else {
            None
        };
        if let Some(line) = status {
            line.render(render::take_line(&mut body), buf)
        }
        if self.width != body.width {
            self.reflow(row, body.width);
        }
        self.viewport = usize::from(body.height);
        self.scroll = self
            .scroll
            .min(self.lines.len().saturating_sub(self.viewport));
        for (line, rect) in self.lines.iter().skip(self.scroll).zip(body.rows()) {
            line.render(rect, buf);
        }
        None
    }

    fn reflow(&mut self, row: &TrajectoryRow, width: u16) {
        // Markdown and tool displays insert different indentation on continuation
        // lines. Count non-space characters and keep the original offset across
        // consecutive drag frames, even when a taller viewport clamps the top.
        if self.reading.is_none() && self.scroll > 0 && self.scroll < self.lines.len() {
            self.reading = Some(self.lines[..self.scroll].iter().map(content_length).sum());
        }
        self.width = width;
        self.lines = self.format(row);
        if let Some(mut offset) = self.reading {
            self.scroll = self
                .lines
                .iter()
                .position(|line| {
                    let count = content_length(line);
                    if count > offset {
                        return true;
                    }
                    offset -= count;
                    false
                })
                .unwrap_or(self.lines.len());
        }
    }

    fn format(&self, row: &TrajectoryRow) -> Vec<Line<'static>> {
        let mut lines = Vec::new();
        let mut text = self.text.as_str();
        if self.section == DetailSection::Overview {
            lines = crate::wrapping::word_wrap_lines(
                summary::overview(row, self.width),
                usize::from(self.width),
            );
            text = text
                .strip_prefix(&row.label)
                .unwrap_or(text)
                .trim_start_matches('\n');
            if !text.is_empty() {
                lines.push(Line::default())
            }
        }
        if let Some(tool) = &self.tool {
            lines.extend(tool.transcript_lines(self.width));
        } else if text.is_empty()
            && self.pending.is_none()
            && self.error.is_none()
            && lines.is_empty()
        {
            lines.push(Line::from("No displayable content recorded").dim());
        } else if !text.is_empty() {
            if matches!(
                row.kind,
                RowKind::Assistant | RowKind::Reasoning | RowKind::User | RowKind::Steering
            ) {
                lines.extend(
                    crate::markdown_render::render_document_lines(text, self.width, None)
                        .into_iter()
                        .map(|l| l.line),
                );
            } else {
                let raw: Vec<_> =
                    if self.section == DetailSection::Input && row.label == "apply_patch" {
                        crate::render::highlight::highlight_code_to_lines(text, "diff")
                    } else {
                        text.lines().map(|s| Line::from(s.to_owned())).collect()
                    };
                lines.extend(crate::wrapping::word_wrap_lines(
                    raw,
                    usize::from(self.width),
                ));
            }
        }
        lines
    }
}

fn content_length(line: &Line<'_>) -> usize {
    line.spans
        .iter()
        .flat_map(|span| span.content.chars())
        .filter(|ch| !ch.is_whitespace())
        .count()
        .max(1)
}

#[cfg(test)]
mod tests;
