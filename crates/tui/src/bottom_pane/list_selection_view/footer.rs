//! A selection list's footer: the note a surface adds and the keys it
//! takes, both wrapped to the list's width, and the rows they need.

use ratatui::{buffer::Buffer, layout::Rect, style::Stylize, text::Line, widgets::Widget};

/// The footer laid out at `width`.
pub(super) struct Footer {
    /// The note a surface wrote, wrapped.
    pub(super) note: Vec<Line<'static>>,
    /// The keys, wrapped whole hint by whole hint.
    pub(super) hint: Vec<Line<'static>>,
}

impl Footer {
    pub(super) fn new(
        note: Option<Line<'static>>,
        hint: Option<&str>,
        width: u16,
        height: u16,
    ) -> Self {
        let hint = crate::key_hint::fit_hints(hint.unwrap_or_default(), width, height);
        let mut note = note.map_or_else(Vec::new, |note| {
            crate::wrapping::word_wrap_lines([note], usize::from(width.max(1)))
        });
        note.truncate(usize::from(height).saturating_sub(hint.len()));
        Self { note, hint }
    }

    pub(super) fn render(self, area: Rect, buf: &mut Buffer) {
        let indent = if area.width > 4 { 2 } else { 0 };
        let area = Rect::new(area.x + indent, area.y, area.width - indent, area.height);
        let lines = self
            .note
            .into_iter()
            .chain(self.hint.into_iter().map(|line| line.dim()));
        for (line, row) in lines.zip(area.rows()) {
            line.render(row, buf);
        }
    }

    /// The rows the footer needs, note and keys together.
    pub(super) fn height(&self) -> u16 {
        self.note.len() as u16 + self.hint.len() as u16
    }
}
