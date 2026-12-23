//! The patch the model is still writing, as its own entry: a live header
//! (`• Previewing src/lib.rs (+1 -0)` with a clock) and the newest rows of
//! the diff under it, replaced in place as the input streams. It stands
//! beside the run's other entries instead of taking the bottom pane's
//! status line, so **Working** keeps showing there.
//!
//! A preview is transient: nothing about it is committed. The call's own
//! entry takes its place when the tool starts, and the entry is then the
//! call's (`PatchPreviewCell::take_over`) — one cell of the transcript that
//! changes from the preview into the call rather than leaving a `Previewing`
//! header standing beside it.

use std::sync::Arc;
use std::time::Instant;

use hanafubuki_agent_contracts::{AgentPatchLineKind, AgentPatchPreview};
use ratatui::style::Stylize;
use ratatui::text::{Line, Span};

use super::{plain_lines, ActivityDisclosure, HistoryCell, LiveCell, ToolCallCell};
use crate::render::line_utils::prefix_lines;
use crate::shimmer::{live_tick, pulsing_bullet};
use crate::status_indicator_widget::fmt_elapsed_tenths;
use crate::text_formatting::strip_terminal_controls;
use crate::wrapping::{word_wrap_line, RtOptions};

/// The rows of the newest hunk a preview shows.
const PREVIEW_LINES: usize = 3;

#[derive(Debug)]
pub(crate) struct PatchPreviewCell {
    /// What the header names and counts, and the rows under it; `None` once
    /// the call that it previewed took the entry over.
    preview: Option<AgentPatchPreview>,
    file_count: usize,
    pub(crate) turn: Arc<super::TurnTools>,
    started: Instant,
    /// When the preview ended with no call to show: its clock shows the time
    /// it ran then, and stops.
    ended: Option<Instant>,
    /// The call it belongs to, for its activity id.
    call_id: String,
    /// The call's own entry, once the tool started: what the entry shows
    /// from then on. It is live itself, so the call changes as it runs
    /// without this cell holding its state.
    call: Option<Arc<LiveCell<ToolCallCell>>>,
}

impl PatchPreviewCell {
    pub(crate) fn new(
        call_id: String,
        preview: AgentPatchPreview,
        turn: Arc<super::TurnTools>,
    ) -> Self {
        Self {
            file_count: preview.named_file_count(),
            preview: Some(preview),
            turn,
            started: Instant::now(),
            ended: None,
            call_id,
            call: None,
        }
    }

    /// The frames written so far; the header says which file, and the rows
    /// end where the newest input does.
    pub(crate) fn update(&mut self, preview: AgentPatchPreview) {
        self.file_count = preview.named_file_count();
        self.preview = Some(preview);
    }

    /// The preview ended with no call to show (the turn ended, or the call
    /// it previewed never started): the entry stays as it last stood,
    /// without its clock counting on.
    pub(crate) fn finish(&mut self) {
        self.ended.get_or_insert_with(Instant::now);
    }

    /// The call the preview was of started: the entry is the call's from
    /// then on, its clock gone with the preview. The call's own entry is
    /// `call`, which the chat keeps for the rest of the run.
    pub(crate) fn take_over(&mut self, call: Arc<LiveCell<ToolCallCell>>) {
        self.preview = None;
        self.call = Some(call);
    }

    /// The lines as they stand at `now`: a test can move the clock ahead
    /// of the wall clock and see the running clock has not moved once the
    /// preview ended.
    pub(crate) fn display_lines_at(&self, width: u16, now: Instant) -> Vec<Line<'static>> {
        if let Some(call) = &self.call {
            return call.cell().display_lines(width);
        }
        if self.preview.is_none() {
            return Vec::new();
        }
        let columns = usize::from(width).saturating_sub(4).max(1);
        let header = word_wrap_line(
            &Line::from(self.header(now)),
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

    /// The time the header prints: `ended` once it ended, the caller's
    /// clock while it runs.
    fn display_now(&self, now: Instant) -> Instant {
        self.ended.unwrap_or(now)
    }

    fn header(&self, now: Instant) -> Vec<Span<'static>> {
        let Some(preview) = &self.preview else {
            return Vec::new();
        };
        let mut spans = vec![
            if self.ended.is_none() {
                pulsing_bullet(self.started.elapsed())
            } else {
                "•".dim()
            },
            " ".into(),
            "Previewing".bold(),
        ];
        let files = &preview.files;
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
        if self.file_count > 1 {
            spans.push(format!(" and {} more", self.file_count - 1).dim());
        }
        let elapsed = self.display_now(now) - self.started;
        spans.push(format!(" · {}", fmt_elapsed_tenths(elapsed)).dim());
        spans
    }

    /// The newest rows of the last file's diff, `+` and `-` marked, so the
    /// entry grows down the screen as the model writes.
    fn rows(&self, columns: usize) -> Vec<Line<'static>> {
        let Some(file) = self
            .preview
            .as_ref()
            .and_then(|preview| preview.files.last())
        else {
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
    fn tool_turn(&self) -> Option<Arc<super::TurnTools>> {
        Some(self.turn.clone())
    }
    fn display_lines(&self, width: u16) -> Vec<Line<'static>> {
        self.display_lines_at(width, Instant::now())
    }

    fn raw_lines(&self) -> Vec<Line<'static>> {
        if let Some(call) = &self.call {
            return call.cell().raw_lines();
        }
        plain_lines(self.display_lines(u16::MAX))
    }

    fn transcript_lines(&self, width: u16) -> Vec<Line<'static>> {
        match &self.call {
            Some(call) => call.cell().transcript_lines(width),
            None => self.display_lines(width),
        }
    }

    fn compact_lines(&self, width: u16) -> Vec<Line<'static>> {
        match &self.call {
            Some(call) => call.cell().compact_lines(width),
            None => self.display_lines(width),
        }
    }

    fn expanded_lines(&self, width: u16) -> Vec<Line<'static>> {
        match &self.call {
            Some(call) => call.cell().expanded_lines(width),
            None => self.display_lines(width),
        }
    }

    fn retained_lines(&self, width: u16, detailed: bool) -> Vec<Line<'static>> {
        match &self.call {
            Some(call) => call.cell().retained_lines(width, detailed),
            None => self.display_lines(width),
        }
    }

    fn activity_ids(&self) -> Vec<String> {
        match &self.call {
            Some(call) => call.cell().activity_ids(),
            None => vec![format!("preview:{}", self.call_id)],
        }
    }

    fn activity_disclosure(&self, width: u16) -> Option<ActivityDisclosure> {
        self.call.as_ref()?.cell().activity_disclosure(width)
    }

    /// The call's own changes are this cell's: it shows the call's entry.
    fn content_revision(&self) -> u64 {
        self.call.as_ref().map_or(0, |call| call.revision())
    }

    fn transcript_animation_tick(&self) -> Option<u64> {
        if let Some(call) = &self.call {
            return call.cell().transcript_animation_tick();
        }
        if self.ended.is_some() {
            return None;
        }
        self.preview.as_ref()?;
        Some(live_tick(self.started.elapsed()))
    }
}
