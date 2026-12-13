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
    /// Both arrive styled — the note as the surface wrote it, the keys the
    /// way every hint shows them — so a wrap keeps each span as it is and
    /// only decides where the rows end.
    pub(super) fn new(
        note: Option<Line<'static>>,
        hint: Option<Line<'static>>,
        width: u16,
    ) -> Self {
        let width = usize::from(width.max(1));
        let note = note.map_or_else(Vec::new, |note| {
            crate::wrapping::word_wrap_lines([note], width)
        });
        let hint = hint.map_or_else(Vec::new, |hint| {
            crate::wrapping::word_wrap_lines([hint], width)
        });
        Self { note, hint }
    }

    pub(super) fn render(self, area: Rect, buf: &mut Buffer) {
        let indent = 2.min(area.width);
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
