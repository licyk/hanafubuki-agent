use super::*;
use ratatui::layout::Position;
use std::ops::{Range, RangeInclusive};

mod controls;
mod paint;

#[derive(Clone, Copy, Default, PartialEq)]
enum Mode {
    #[default]
    Sequence,
    Real,
    Active,
}

struct Span {
    raw: usize,
    lane: usize,
    start: u64,
    end: u64,
}

#[derive(Default)]
pub(super) struct Timeline {
    mode: Mode,
    spans: Vec<Span>,
    bounds: Range<u64>,
    window: Option<Range<u64>>,
    plot: Rect,
    cells: Vec<Option<usize>>,
    drag: Option<usize>,
    range: Option<Selection>,
}

struct Selection {
    first: TrajectoryKey,
    last: TrajectoryKey,
    rows: RangeInclusive<usize>,
    extending: bool,
    summary: String,
}

impl Timeline {
    pub(super) fn rebuild(&mut self, entries: &[Entry], live: Option<&LiveTurn>) {
        self.drag = None;
        let sequence = self.mode == Mode::Sequence;
        let mut spans = Vec::new();
        for (raw, entry) in entries.iter().enumerate() {
            let row = &entry.row;
            let lane = match row.kind {
                RowKind::Turn
                | RowKind::User
                | RowKind::Steering
                | RowKind::Prompt
                | RowKind::Skill
                | RowKind::Wake
                | RowKind::World => 0,
                RowKind::Request | RowKind::Compaction => 1,
                RowKind::Assistant | RowKind::Reasoning
                    if entry
                        .parent
                        .is_none_or(|p| entries[p].row.request.is_none()) =>
                {
                    1
                }
                RowKind::Tool | RowKind::Shell => 2,
                RowKind::Result
                    if entry
                        .parent
                        .is_none_or(|p| entries[p].row.kind != RowKind::Tool) =>
                {
                    2
                }
                _ => continue,
            };
            let (start, end) = if sequence {
                let slot = spans.len() as u64;
                (slot, slot)
            } else if let Some(start) = row.started_ms {
                (
                    start,
                    start.saturating_add(row.elapsed_ms.unwrap_or_default()),
                )
            } else {
                continue;
            };
            spans.push(Span {
                raw,
                lane,
                start,
                end,
            });
        }
        if let Some(request) = live.and_then(|l| l.request.as_deref()) {
            if let Some(start) = if sequence {
                Some(spans.len() as u64)
            } else {
                request.started_ms
            } {
                spans.push(Span {
                    raw: entries.len(),
                    lane: 1,
                    start,
                    end: start,
                });
            }
        }
        if !sequence {
            spans.sort_by_key(|s| (s.start, s.end));
            if self.mode == Mode::Active {
                remove_idle(&mut spans);
            }
        }
        let start = spans.first().map_or(0, |s| s.start);
        let end = spans
            .iter()
            .map(|s| s.end)
            .max()
            .unwrap_or_default()
            .saturating_add(1);
        self.bounds = start..end;
        if self
            .window
            .as_ref()
            .is_some_and(|w| w.end <= start || w.start >= end)
        {
            self.window = None;
        }
        self.spans = spans;
        self.plot = Rect::default();
        if let Some(range) = self.range.take() {
            let first = entries.iter().position(|e| e.row.key == range.first);
            let last = entries.iter().position(|e| e.row.key == range.last);
            if let Some((start, end)) = first.zip(last) {
                self.select(entries, start, end, range.extending);
            }
        }
    }

    fn domain(&self) -> Range<u64> {
        self.window.clone().unwrap_or_else(|| self.bounds.clone())
    }

    fn select(&mut self, entries: &[Entry], first: usize, last: usize, extending: bool) {
        let rows = first.min(last)..=first.max(last);
        self.range = Some(Selection {
            first: entries[first].row.key,
            last: entries[last].row.key,
            summary: range_summary(&entries[rows.clone()]),
            rows,
            extending,
        });
    }

    pub(super) fn extend(&mut self, entries: &[Entry], raw: usize) {
        let Some(range) = self.range.as_ref().filter(|range| range.extending) else {
            return;
        };
        let first = if entries[*range.rows.start()].row.key == range.first {
            *range.rows.start()
        } else {
            *range.rows.end()
        };
        self.select(entries, first, raw, true);
    }

    pub(super) fn clear_range(&mut self) -> bool {
        self.drag = None;
        self.range.take().is_some()
    }

    pub(super) fn has_range(&self) -> bool {
        self.range.is_some()
    }

    pub(super) fn contains(&self, raw: usize) -> bool {
        self.range.as_ref().is_some_and(|r| r.rows.contains(&raw))
    }

    fn zoom(&mut self, inward: bool, center: Option<u64>) {
        let domain = self.domain();
        let span = domain.end.saturating_sub(domain.start).max(1);
        let focus = center
            .filter(|n| domain.contains(n))
            .unwrap_or_else(|| domain.start + span / 2);
        let new_span = if inward {
            span.div_ceil(2)
        } else {
            span.saturating_mul(2)
        };
        let before = scale(focus.saturating_sub(domain.start), new_span, span);
        self.set_window(focus.saturating_sub(before), new_span);
    }

    fn pan(&mut self, right: bool) {
        let domain = self.domain();
        let span = domain.end.saturating_sub(domain.start);
        let step = (span / 3).max(1);
        let start = if right {
            domain.start.saturating_add(step)
        } else {
            domain.start.saturating_sub(step)
        };
        self.set_window(start, span);
    }

    fn set_window(&mut self, start: u64, span: u64) {
        self.window = if span >= self.bounds.end.saturating_sub(self.bounds.start) {
            None
        } else {
            let start = start.max(self.bounds.start).min(self.bounds.end - span);
            Some(start..start + span)
        };
        self.plot = Rect::default();
    }

    fn hit(&self, point: Position) -> Option<usize> {
        if !self.plot.contains(point) {
            return None;
        }
        let index = usize::from(point.y - self.plot.y) * usize::from(self.plot.width)
            + usize::from(point.x - self.plot.x);
        self.cells.get(index).copied().flatten()
    }
}

fn scale(value: u64, multiplier: u64, divisor: u64) -> u64 {
    (u128::from(value) * u128::from(multiplier) / u128::from(divisor.max(1))) as u64
}

// Spans are ordered by start time. Parallel work contributes the union of
// its intervals. Subtracting each call's duration would count overlap twice.
fn remove_idle(spans: &mut [Span]) {
    let mut covered = 0;
    let mut idle = 0;
    for span in spans {
        idle += span.start.saturating_sub(covered);
        covered = covered.max(span.end);
        span.start -= idle;
        span.end -= idle;
    }
}

fn range_summary(entries: &[Entry]) -> String {
    let mut requests = 0;
    let mut reported = 0;
    let mut estimated = 0;
    let (mut input, mut output) = (0u64, 0u64);
    let mut outputs = 0;
    for sample in entries.iter().filter_map(|e| e.row.request.as_deref()) {
        requests += 1;
        if let Some(usage) = sample.reported {
            reported += 1;
            output = output.saturating_add(usage.output);
            outputs += 1;
        } else {
            if sample.estimated_input.is_some() {
                estimated += 1;
            }
            if let Some(count) = sample.estimated_output {
                output = output.saturating_add(count);
                outputs += 1;
            }
        }
        input = input.saturating_add(sample.input().unwrap_or_default());
    }
    let partial = if requests > reported + estimated || requests > outputs {
        " · partial"
    } else {
        ""
    };
    let approx = if estimated > 0 { "≈" } else { "" };
    let out_marker = if outputs > reported { "≈" } else { "" };
    let inputs = summary::number((reported + estimated > 0).then_some(input));
    let outputs = summary::number((outputs > 0).then_some(output));
    let rows = if entries.len() == 1 {
        "1 row".to_string()
    } else {
        format!("{} rows", entries.len())
    };
    let noun = if requests == 1 { "request" } else { "requests" };
    format!("{rows} · {requests} {noun} · {approx}{inputs} in · {out_marker}{outputs} out{partial}")
}

#[cfg(test)]
mod tests;
