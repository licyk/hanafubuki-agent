// Modified from OpenAI Codex cf3ff1530d82 (Apache-2.0).

use std::ops::Range;

use ratatui::{style::Stylize, text::Line};

pub(crate) fn shortcut(keys: &str, label: &str) -> Line<'static> {
    Line::from(crate::key_hint::hint_spans(keys, label))
}

/// Measured columns keep pointer targets in step with the hints that fit.
pub(crate) struct HintLine {
    pub(crate) line: Line<'static>,
    pub(crate) items: Vec<Range<u16>>,
}

impl HintLine {
    /// The hints on one row, cut with `…` where they do not fit: a surface
    /// with a single row to give asks for this.
    pub(crate) fn new(hints: impl IntoIterator<Item = Line<'static>>, width: u16) -> Self {
        let mut hints = hints.into_iter().peekable();
        let mut line = Line::default();
        let mut items = Vec::new();
        let mut end = 0;
        while let Some(hint) = hints.next() {
            let start = end + if items.is_empty() { 0 } else { 3 };
            let next = start + hint.width();
            if next + usize::from(hints.peek().is_some()) * 2 > usize::from(width) {
                if width > 0 {
                    line.push_span(if items.is_empty() { "…" } else { " …" }.dim());
                }
                break;
            }
            if !items.is_empty() {
                line.push_span(" · ".dim());
            }
            line.extend(hint.spans);
            items.push(start as u16..next as u16);
            end = next;
        }
        Self { line, items }
    }

    /// The hints in the rows `width` allows, whole hint by whole hint: a row
    /// ends before the hint that would not fit, so a shortcut and its label
    /// are never parted. A surface with rows to spare asks for this.
    pub(crate) fn wrapped(hints: impl IntoIterator<Item = Line<'static>>, width: u16) -> Vec<Self> {
        let width = usize::from(width.max(1));
        let mut rows: Vec<Vec<Line<'static>>> = Vec::new();
        let mut used = 0usize;
        for hint in hints {
            let hint_width = hint.width();
            let separator = if rows.last().is_some_and(|row| !row.is_empty()) {
                3
            } else {
                0
            };
            if rows.is_empty() || (separator > 0 && used + separator + hint_width > width) {
                rows.push(Vec::new());
                used = 0;
            }
            let row = rows.last_mut().expect("a row is open");
            if !row.is_empty() {
                used += 3;
            }
            row.push(hint);
            used += hint_width;
        }
        rows.into_iter()
            .map(|row| Self::new(row, width as u16))
            .collect()
    }
}
