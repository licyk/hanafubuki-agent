//! An independently disclosed activity, updated from backend snapshots.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use hanafubuki_agent_session_types::PermissionReviewStatus;
use ratatui::style::Stylize;
use ratatui::text::{Line, Span};

use super::{raw_lines_from_source, ActivityDisclosure, HistoryCell};
use crate::agent_bridge::WorkSnapshot;
use crate::render::line_utils::prefix_lines;
use crate::shimmer::{pulsing_bullet, shimmer_spans, FRAME_INTERVAL};
use crate::status_indicator_widget::fmt_elapsed_tenths;
use crate::wrapping::{word_wrap_lines, RtOptions};

#[derive(Debug)]
pub(crate) struct WorkCell {
    snapshot: WorkSnapshot,
    timed: bool,
    pub(crate) turn: Option<std::sync::Arc<super::TurnTools>>,
}

impl WorkCell {
    pub(crate) fn new(snapshot: WorkSnapshot) -> Self {
        Self {
            snapshot,
            timed: true,
            turn: None,
        }
    }

    pub(crate) fn replayed(item_id: u64, summary: String) -> Self {
        Self {
            snapshot: WorkSnapshot {
                id: format!("compaction:h{item_id}"),
                title: "Context compacted".to_string(),
                subject: None,
                review_status: None,
                text: Some(summary),
                started_at: 0,
                completed_at: Some(0),
                warning: None,
                committed: false,
            },
            timed: false,
            turn: None,
        }
    }

    pub(crate) fn finished(&self) -> bool {
        self.snapshot.completed_at.is_some()
    }

    pub(crate) fn update(&mut self, mut snapshot: WorkSnapshot) {
        if self.finished() {
            return;
        }
        if snapshot.text.as_ref().is_none_or(String::is_empty) {
            snapshot.text = self.snapshot.text.take();
        }
        self.snapshot = snapshot;
    }

    fn elapsed(&self) -> Duration {
        let end = self.snapshot.completed_at.unwrap_or_else(|| {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis() as u64
        });
        Duration::from_millis(end.saturating_sub(self.snapshot.started_at))
    }

    fn header(&self, columns: usize) -> Line<'static> {
        let elapsed = self.elapsed();
        let duration = if self.timed {
            format!(" · {}", fmt_elapsed_tenths(elapsed))
        } else {
            String::new()
        };
        let mut spans = vec![self.bullet(elapsed), " ".into()];
        if self.finished() {
            spans.push(self.snapshot.title.clone().dim());
        } else {
            spans.extend(shimmer_spans(
                &self.snapshot.title,
                elapsed,
                columns.saturating_sub(2),
            ));
        }
        spans.push(duration.dim());
        Line::from(spans)
    }

    fn bullet(&self, elapsed: Duration) -> Span<'static> {
        match self.snapshot.review_status {
            Some(PermissionReviewStatus::Reviewing) => pulsing_bullet(elapsed),
            Some(PermissionReviewStatus::Approved) => "•".green().bold(),
            Some(
                PermissionReviewStatus::Denied
                | PermissionReviewStatus::TimedOut
                | PermissionReviewStatus::Failed
                | PermissionReviewStatus::Aborted,
            ) => "•".red().bold(),
            None if !self.finished() => pulsing_bullet(elapsed),
            None => "•".dim(),
        }
    }

    fn text(&self) -> &str {
        self.snapshot.text.as_deref().unwrap_or_default()
    }
}

impl HistoryCell for WorkCell {
    fn tool_turn(&self) -> Option<std::sync::Arc<super::TurnTools>> {
        self.turn.clone()
    }
    fn display_lines(&self, width: u16) -> Vec<Line<'static>> {
        let mut lines = vec![self.header(usize::from(width))];
        if self.snapshot.review_status == Some(PermissionReviewStatus::Approved) {
            return lines;
        }
        if let Some(subject) = &self.snapshot.subject {
            let body = word_wrap_lines(
                raw_lines_from_source(subject),
                RtOptions::new(usize::from(width.saturating_sub(4)).max(1)),
            );
            lines.extend(prefix_lines(body, "  └ ".into(), "    ".into()));
        }
        lines
    }

    fn transcript_lines(&self, width: u16) -> Vec<Line<'static>> {
        let mut lines = self.display_lines(width);
        if self.snapshot.review_status == Some(PermissionReviewStatus::Approved) {
            if let Some(subject) = &self.snapshot.subject {
                let body = word_wrap_lines(
                    raw_lines_from_source(subject),
                    RtOptions::new(usize::from(width.saturating_sub(4)).max(1)),
                );
                lines.extend(prefix_lines(body, "  └ ".into(), "    ".into()));
            }
        }
        let mut body = Vec::new();
        crate::markdown::append_markdown(
            self.text(),
            Some(usize::from(width.saturating_sub(2)).max(1)),
            None,
            &mut body,
        );
        lines.extend(prefix_lines(body, "  ".into(), "  ".into()));
        lines
    }

    fn raw_lines(&self) -> Vec<Line<'static>> {
        let mut lines = vec![self.header(usize::MAX)];
        if let Some(subject) = &self.snapshot.subject {
            lines.extend(prefix_lines(
                raw_lines_from_source(subject),
                "  └ ".into(),
                "    ".into(),
            ));
        }
        lines.extend(raw_lines_from_source(self.text()));
        lines
    }

    fn copy_source(&self) -> Option<String> {
        (!self.text().is_empty()).then(|| self.text().to_string())
    }

    fn activity_ids(&self) -> Vec<String> {
        if self.text().is_empty() && self.snapshot.subject.is_none() {
            Vec::new()
        } else {
            vec![self.snapshot.id.clone()]
        }
    }

    fn activity_disclosure(&self, _width: u16) -> Option<ActivityDisclosure> {
        (!self.text().is_empty()
            || (self.snapshot.review_status == Some(PermissionReviewStatus::Approved)
                && self.snapshot.subject.is_some()))
        .then_some(ActivityDisclosure::Generic)
    }

    fn transcript_animation_tick(&self) -> Option<u64> {
        (!self.finished()).then(|| (self.elapsed().as_millis() / FRAME_INTERVAL.as_millis()) as u64)
    }
}

#[cfg(test)]
mod tests;
