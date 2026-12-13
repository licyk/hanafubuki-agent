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
        Footer::fit(
            hints
                .into_iter()
                .map(|line| Hint::<()> {
                    line,
                    action: None,
                    priority: 0,
                })
                .collect(),
            width,
            u16::MAX,
        )
        .lines
        .into_iter()
        .map(|line| Self {
            line,
            items: Vec::new(),
        })
        .collect()
    }
}

use ratatui::{buffer::Buffer, layout::Rect, text::Span, widgets::Widget};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

/// The action travels with the hint, including any continuation lines.
/// Plain guidance has no target.
pub(crate) struct Hint<A> {
    pub(crate) line: Line<'static>,
    pub(crate) action: Option<A>,
    pub(crate) priority: u8,
}

impl<A> Hint<A> {
    pub(crate) fn control(focused: bool, keys: &str, label: &str, action: A, priority: u8) -> Self {
        if focused {
            Self::key(keys, label, Some(action), priority)
        } else {
            Self {
                line: Line::from(label.to_owned()).underlined(),
                action: Some(action),
                priority,
            }
        }
    }

    pub(crate) fn key(keys: &str, label: &str, action: Option<A>, priority: u8) -> Self {
        Self {
            line: shortcut(keys, label),
            action,
            priority,
        }
    }
}

#[derive(Default)]
pub(crate) struct Footer<A> {
    pub(crate) lines: Vec<Line<'static>>,
    hits: Vec<(Rect, A)>,
}

impl<A: Clone> Footer<A> {
    pub(crate) fn fit(mut hints: Vec<Hint<A>>, width: u16, height: u16) -> Self {
        if width == 0 || height == 0 {
            return Self {
                lines: vec![],
                hits: vec![],
            };
        }
        loop {
            let mut footer = Self {
                lines: vec![],
                hits: vec![],
            };
            for hint in &hints {
                footer.append(hint, width);
            }
            if footer.lines.len() <= usize::from(height) || hints.len() <= 1 {
                footer.lines.truncate(usize::from(height));
                footer.hits.retain(|(r, _)| r.y < height);
                return footer;
            }
            // Prefer the earlier of two equally important actions.
            let drop = hints
                .iter()
                .enumerate()
                .rev()
                .min_by_key(|(_, h)| h.priority)
                .unwrap()
                .0;
            hints.remove(drop);
        }
    }

    pub(crate) fn height(&self) -> u16 {
        self.lines.len() as u16
    }

    pub(crate) fn paint(self, area: Rect, buf: &mut Buffer) -> Vec<(Rect, A)> {
        for (row, line) in area.rows().zip(self.lines) {
            line.render(row, buf);
        }
        self.hits
            .into_iter()
            .filter_map(|(mut rect, action)| {
                if rect.right() > area.width || rect.y >= area.height {
                    return None;
                }
                rect.x += area.x;
                rect.y += area.y;
                Some((rect, action))
            })
            .collect()
    }

    fn append(&mut self, hint: &Hint<A>, width: u16) {
        let width = usize::from(width);
        let size = hint.line.width();
        if size == 0 {
            return;
        }
        if size <= width {
            let new_row = self
                .lines
                .last()
                .is_none_or(|line| line.width() + 3 + size > width);
            if new_row {
                self.lines.push(Line::default());
            }
            self.fragment(hint.line.clone(), hint.action.as_ref(), !new_row);
            return;
        }
        // shortcut() writes the entire binding, even a chord, in one span.
        let [keys, label] = hint.line.spans.as_slice() else {
            self.omitted();
            return;
        };
        if keys.width() > width {
            self.omitted();
            return;
        }
        let mut part = Line::from(keys.clone());
        let mut used = keys.width();
        let mut description = String::new();
        for word in label.content.split_word_bounds() {
            if used + word.width() > width && word.width() <= width && !word.trim().is_empty() {
                self.flush(&mut part, &mut description, label, hint.action.as_ref());
                used = 0;
            }
            for grapheme in word.graphemes(true) {
                let columns = grapheme.width();
                if used + columns > width {
                    self.flush(&mut part, &mut description, label, hint.action.as_ref());
                    used = 0;
                }
                if columns > width {
                    self.omitted();
                    continue;
                }
                if used > 0 || !grapheme.trim().is_empty() {
                    description.push_str(grapheme);
                    used += columns;
                }
            }
        }
        self.flush(&mut part, &mut description, label, hint.action.as_ref());
    }

    fn flush(
        &mut self,
        part: &mut Line<'static>,
        text: &mut String,
        label: &Span<'_>,
        action: Option<&A>,
    ) {
        if !text.trim_end().is_empty() {
            part.push_span(Span::styled(text.trim_end().to_owned(), label.style));
        }
        text.clear();
        if part.width() != 0 {
            self.lines.push(Line::default());
            self.fragment(std::mem::take(part), action, false);
        }
    }

    fn omitted(&mut self) {
        self.lines.push(Line::from("…".dim()));
    }

    fn fragment(&mut self, part: Line<'static>, action: Option<&A>, separator: bool) {
        let y = self.lines.len() - 1;
        let line = &mut self.lines[y];
        if separator {
            line.push_span(" · ".dim());
        }
        if let Some(action) = action {
            self.hits.push((
                Rect::new(line.width() as u16, y as u16, part.width() as u16, 1),
                action.clone(),
            ));
        }
        line.extend(part.spans);
    }
}

#[cfg(test)]
mod tests;
