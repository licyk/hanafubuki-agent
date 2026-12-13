//! The last picture a side pane showed, kept while it slides out: a closed
//! pane's conversation is torn down the moment it closes, so the slide draws
//! what was there instead of the pane itself.

use ratatui::buffer::{Buffer, Cell, CellWidth};
use ratatui::layout::Rect;

/// Keep the reading width while the visible edge moves. Painting in
/// screen coordinates keeps links and selection in the same coordinate
/// space as the pointer. At rest we paint straight into the terminal.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Viewport {
    pub(crate) visible: Rect,
    pub(crate) content: Rect,
}

impl Viewport {
    pub(crate) fn new(visible: Rect, width: u16) -> Self {
        let content = Rect {
            width: width.max(visible.width).min(u16::MAX - visible.x),
            ..visible
        };
        Self { visible, content }
    }

    pub(crate) fn paint<T>(self, buf: &mut Buffer, draw: impl FnOnce(Rect, &mut Buffer) -> T) -> T {
        if self.content == self.visible || self.visible.is_empty() {
            return draw(self.visible, buf);
        }
        let mut pane = Buffer::empty(self.content);
        let result = draw(self.content, &mut pane);
        for point in self.visible.intersection(buf.area).positions() {
            let cell = &mut pane[point];
            if cell.cell_width() > self.visible.right() - point.x {
                buf[point].reset();
            } else {
                std::mem::swap(&mut buf[point], cell);
            }
        }
        result
    }

    pub(crate) fn clip_hits(self, hits: &mut Vec<Rect>) {
        if self.content != self.visible {
            hits.retain_mut(|hit| {
                *hit = self.visible.intersection(*hit);
                !hit.is_empty()
            });
        }
    }
}

/// Cells of a pane as it last stood, with the rectangle they filled.
pub(crate) struct PaneSnapshot {
    area: Rect,
    cells: Vec<Cell>,
}

impl PaneSnapshot {
    /// `area` of `buffer` as it is.
    pub(crate) fn take(area: Rect, buffer: &Buffer) -> Self {
        let mut cells = Vec::with_capacity(usize::from(area.width) * usize::from(area.height));
        for y in area.top()..area.bottom() {
            for x in area.left()..area.right() {
                cells.push(buffer[(x, y)].clone());
            }
        }
        Self { area, cells }
    }

    /// The picture drawn into `target`, as much of it as `target` has room
    /// for from its left edge: the pane narrowed, its content with it.
    pub(crate) fn paint(&self, target: Rect, buffer: &mut Buffer) {
        if self.area.width == 0 || self.area.height == 0 {
            return;
        }
        let width = target.width.min(self.area.width);
        for (row, y) in (target.top()..target.bottom()).enumerate() {
            if row >= usize::from(self.area.height) {
                break;
            }
            for column in 0..usize::from(width) {
                let source = row * usize::from(self.area.width) + column;
                let Some(cell) = self.cells.get(source) else {
                    break;
                };
                if let Some(destination) = buffer.cell_mut((target.x + column as u16, y)) {
                    if column + usize::from(cell.cell_width()) > usize::from(width) {
                        destination.reset();
                    } else {
                        *destination = cell.clone();
                    }
                }
            }
        }
    }

    /// The pane as it stood; `None` before anything was drawn.
    #[cfg(test)]
    pub(crate) fn area(&self) -> Rect {
        self.area
    }
}

#[cfg(test)]
mod tests;
