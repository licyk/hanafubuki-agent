//! The patch the model is still writing, as its own entry: a live header
//! (`• Previewing src/lib.rs (+1 -0)` with a clock) and the newest rows of
//! the diff under it, replaced in place as the input streams. It stands
//! beside the run's other entries instead of taking the bottom pane's
//! status line, so **Working** keeps showing there.
//!
//! A preview is transient: nothing about it is committed, and the call's
//! own entry replaces it when the tool starts, which stops its clock.

use std::time::Instant;

use hanafubuki_agent::{AgentPatchLineKind, AgentPatchPreview};
use ratatui::style::Stylize;
use ratatui::text::{Line, Span};

use super::{plain_lines, ActivityDisclosure, HistoryCell};
use crate::render::line_utils::prefix_lines;
use crate::shimmer::spinner;
use crate::status_indicator_widget::fmt_elapsed_tenths;
use crate::text_formatting::strip_terminal_controls;
use crate::wrapping::{word_wrap_line, RtOptions};

/// The rows of the newest hunk a preview shows.
const PREVIEW_LINES: usize = 3;
/// The header's clock ticks in tenths of a second.
const CLOCK_TICK_MILLIS: u128 = 100;

#[derive(Debug)]
pub(crate) struct PatchPreviewCell {
    /// What the header names and counts, and the rows under it.
    preview: AgentPatchPreview,
    started: Instant,
    /// When the preview ended: its clock shows the run's length from then
    /// on, and stops.
    ended: Option<Instant>,
    /// The call it belongs to, for its activity id.
    call_id: String,
}

impl PatchPreviewCell {
    pub(crate) fn new(call_id: String, preview: AgentPatchPreview) -> Self {
        Self {
            preview,
            started: Instant::now(),
            ended: None,
            call_id,
        }
    }

    /// The frames written so far; the header says which file, and the rows
    /// end where the newest input does.
    pub(crate) fn update(&mut self, preview: AgentPatchPreview) {
        self.preview = preview;
    }

    /// The preview ended: the entry stays as it last stood, without its
    /// clock counting on.
    pub(crate) fn finish(&mut self) {
        self.ended = Some(Instant::now());
    }

    fn header(&self) -> Vec<Span<'static>> {
        let mut spans = vec![
            spinner(Some(self.started), self.ended.is_none()),
            " ".into(),
            "Previewing".bold(),
        ];
        let files = &self.preview.files;
        if let Some(file) = files.last() {
            spans.push(" ".into());
            spans.push(strip_terminal_controls(&file.path).into());
            spans.push(" ".into());
            spans.extend([
                "(".into(),
                format!("+{}", file.added).green(),
                " ".into(),
                format!("-{}", file.removed).red(),
                ")".into(),
            ]);
        }
        if files.len() > 1 {
            spans.push(format!(" and {} more", files.len() - 1).dim());
        }
        let elapsed = self.ended.unwrap_or_else(Instant::now) - self.started;
        spans.push(format!(" · {}", fmt_elapsed_tenths(elapsed)).dim());
        spans
    }

    /// The newest rows of the last file's diff, `+` and `-` marked, so the
    /// entry grows down the screen as the model writes.
    fn rows(&self, columns: usize) -> Vec<Line<'static>> {
        let Some(file) = self.preview.files.last() else {
            return Vec::new();
        };
        let start = file.lines.len().saturating_sub(PREVIEW_LINES);
        file.lines[start..]
            .iter()
            .map(|line| match line.kind {
                AgentPatchLineKind::Added => Line::from(format!("+{}", line.text)).green(),
                AgentPatchLineKind::Removed => Line::from(format!("-{}", line.text)).red(),
                AgentPatchLineKind::Context => Line::from(format!(" {}", line.text)).dim(),
                AgentPatchLineKind::Hunk | AgentPatchLineKind::Marker => {
                    Line::from(line.text.clone()).dim()
                }
            })
            .flat_map(|line| {
                word_wrap_line(&line, RtOptions::new(columns.max(1)))
                    .iter()
                    .map(crate::render::line_utils::line_to_static)
                    .collect::<Vec<_>>()
            })
            .collect()
    }
}

impl HistoryCell for PatchPreviewCell {
    fn display_lines(&self, width: u16) -> Vec<Line<'static>> {
        let columns = usize::from(width).saturating_sub(4).max(1);
        let header = word_wrap_line(
            &Line::from(self.header()),
            RtOptions::new(usize::from(width).max(1)).subsequent_indent("    ".into()),
        )
        .iter()
        .map(crate::render::line_utils::line_to_static)
        .collect::<Vec<_>>();
        let mut lines = header;
        lines.extend(prefix_lines(
            self.rows(columns),
            "  └ ".dim(),
            "    ".into(),
        ));
        lines
    }

    fn raw_lines(&self) -> Vec<Line<'static>> {
        plain_lines(self.display_lines(u16::MAX))
    }

    fn activity_ids(&self) -> Vec<String> {
        vec![format!("preview:{}", self.call_id)]
    }

    fn activity_disclosure(&self, _width: u16) -> Option<ActivityDisclosure> {
        None
    }

    fn transcript_animation_tick(&self) -> Option<u64> {
        if self.ended.is_some() {
            return None;
        }
        let ticks = self.started.elapsed().as_millis() / CLOCK_TICK_MILLIS;
        Some(u64::try_from(ticks).unwrap_or(u64::MAX))
    }
}
