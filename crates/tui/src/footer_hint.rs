// Modified from OpenAI Codex cf3ff1530d82 (Apache-2.0).

use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::Stylize,
    text::{Line, Span},
    widgets::Widget,
};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

pub(crate) fn shortcut(keys: &str, label: &str) -> Line<'static> {
    if label.is_empty() {
        return Line::from(crate::key_hint::key_label_spans(keys));
    }
    Line::from(crate::key_hint::hint_spans(keys, label))
}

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

impl Hint<crate::key_hint::KeyBinding> {
    pub(crate) fn bound(action: crate::keymap::Action, label: &str, priority: u8) -> Option<Self> {
        let map = crate::keymap::current();
        Some(Self::key(
            &map.primary_label(action)?,
            label,
            Some(map.primary_stroke(action)?),
            priority,
        ))
    }
}

pub(crate) type KeyFooter = Footer<crate::key_hint::KeyBinding>;
pub(crate) type KeyHint = Hint<Keys<crate::key_hint::KeyBinding>>;

/// Compact groups such as ↑/↓ keep separate targets for both keys.
/// The descriptive text uses the last key, including when it wraps.
pub(crate) struct Keys<A>(Vec<(u16, A)>);

impl<A> Hint<A> {
    pub(crate) fn grouped(self) -> Hint<Keys<A>> {
        Hint {
            line: self.line,
            action: self.action.map(|a| Keys(vec![(0, a)])),
            priority: self.priority,
        }
    }
}

impl<A> Hint<Keys<A>> {
    /// For a pair with a combined verb, such as arrows and "switch",
    /// the verb can cycle while each arrow goes to a particular section.
    pub(crate) fn label_action(mut self, action: A) -> Self {
        if let (Some(keys), Some(binding)) = (&mut self.action, self.line.spans.first()) {
            keys.0.push((binding.width() as u16, action));
        }
        self
    }

    pub(crate) fn keys<S: AsRef<str>>(
        pairs: impl IntoIterator<Item = (S, A)>,
        label: &str,
        priority: u8,
    ) -> Self {
        let mut keys = String::new();
        let mut starts = Vec::new();
        for (name, target) in pairs {
            if !keys.is_empty() {
                keys.push('/');
            }
            starts.push((keys.width() as u16, target));
            keys.push_str(name.as_ref());
        }
        Self::key(
            &keys,
            label,
            (!starts.is_empty()).then_some(Keys(starts)),
            priority,
        )
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Footer<A> {
    pub(crate) lines: Vec<Line<'static>>,
    pub(crate) hits: Vec<(Rect, A)>,
}

impl<A: Clone> Footer<A> {
    pub(crate) fn fit_keys(hints: Vec<Hint<Keys<A>>>, width: u16, height: u16) -> Self {
        let mut groups = Vec::new();
        let hints = hints
            .into_iter()
            .map(|hint| Hint {
                line: hint.line,
                action: hint.action.map(|group| {
                    groups.push(group.0);
                    groups.len() - 1
                }),
                priority: hint.priority,
            })
            .collect();
        let layout = Footer::fit(hints, width, height);
        let mut hits = Vec::new();
        let mut last = None;
        for (rect, index) in layout.hits {
            let group = &groups[index];
            if last == Some(index) {
                if let Some((_, action)) = group.last() {
                    hits.push((rect, action.clone()));
                }
                continue;
            }
            last = Some(index);
            for (i, (x, action)) in group.iter().enumerate() {
                let end = group.get(i + 1).map_or(rect.width, |(x, _)| *x);
                if end > *x {
                    hits.push((Rect::new(rect.x + x, rect.y, end - x, 1), action.clone()));
                }
            }
        }
        Self {
            lines: layout.lines,
            hits,
        }
    }

    pub(crate) fn map<B>(self, mut action: impl FnMut(A) -> B) -> Footer<B> {
        Footer {
            lines: self.lines,
            hits: self.hits.into_iter().map(|(r, a)| (r, action(a))).collect(),
        }
    }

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
                footer.truncate(usize::from(height));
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

    pub(crate) fn plain(lines: Vec<Line<'static>>) -> Self {
        Self {
            lines,
            hits: vec![],
        }
    }

    pub(crate) fn truncate(&mut self, height: usize) {
        self.lines.truncate(height);
        self.hits.retain(|(rect, _)| usize::from(rect.y) < height);
    }

    pub(crate) fn stack(&mut self, below: Self) {
        let offset = self.height();
        self.lines.extend(below.lines);
        self.hits
            .extend(below.hits.into_iter().map(|(mut rect, action)| {
                rect.y += offset;
                (rect, action)
            }));
    }

    pub(crate) fn paint(mut self, area: Rect, buf: &mut Buffer) -> Vec<(Rect, A)> {
        for (row, line) in area.rows().zip(std::mem::take(&mut self.lines)) {
            line.render(row, buf);
        }
        self.into_hits(area)
    }

    pub(crate) fn into_hits(self, area: Rect) -> Vec<(Rect, A)> {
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

    pub(crate) fn append(&mut self, hint: &Hint<A>, width: u16) {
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
        let empty_key = Span::default();
        let (keys, label) = match hint.line.spans.as_slice() {
            [keys, label] => (keys, label),
            [text]
                if !text
                    .style
                    .add_modifier
                    .contains(ratatui::style::Modifier::BOLD) =>
            {
                (&empty_key, text)
            }
            _ => {
                self.omitted();
                return;
            }
        };
        if keys.width() > width {
            self.omitted();
            return;
        }
        let mut part = Line::from(keys.clone()).style(hint.line.style);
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
            let line = Line::from(std::mem::take(&mut part.spans)).style(part.style);
            self.fragment(line, action, false);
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
        let style = part.style;
        line.extend(part.spans.into_iter().map(|mut span| {
            span.style = style.patch(span.style);
            span
        }));
    }
}

#[cfg(test)]
mod tests;
