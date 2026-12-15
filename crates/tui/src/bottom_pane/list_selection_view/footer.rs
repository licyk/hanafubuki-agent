//! A selection list's footer: the note a surface adds and the keys it
//! takes, both wrapped to the list's width, and the rows they need.

use ratatui::{buffer::Buffer, layout::Rect, style::Stylize, text::Line, widgets::Widget};

/// The footer laid out at `width`.
pub(super) struct Footer {
    /// The note a surface wrote, wrapped.
    pub(super) note: Vec<Line<'static>>,
    /// The keys, wrapped whole hint by whole hint.
    pub(super) hint: crate::footer_hint::Footer<ratatui::crossterm::event::KeyCode>,
}

impl Footer {
    pub(super) fn new(
        note: Option<Line<'static>>,
        hint: Option<&str>,
        width: u16,
        height: u16,
    ) -> Self {
        let hint = crate::key_hint::fit_controls(hint.unwrap_or_default(), width, height);
        let mut note = note.map_or_else(Vec::new, |note| {
            crate::wrapping::word_wrap_lines([note], usize::from(width.max(1)))
        });
        note.truncate(usize::from(height).saturating_sub(hint.lines.len()));
        Self { note, hint }
    }

    pub(super) fn render(
        mut self,
        area: Rect,
        buf: &mut Buffer,
        buttons: &crate::bottom_pane::ActionButtons,
    ) {
        let indent = if area.width > 4 { 2 } else { 0 };
        for line in &mut self.hint.lines {
            *line = std::mem::take(line).dim();
        }
        let body = buttons.render(area, buf, indent, self.hint);
        let rows = Rect::new(body.x + indent, body.y, body.width - indent, body.height);
        for (line, row) in self.note.into_iter().zip(rows.rows()) {
            line.render(row, buf);
        }
    }

    /// The rows the footer needs, note and keys together.
    pub(super) fn height(&self) -> u16 {
        self.note.len() as u16 + self.hint.height()
    }
}
