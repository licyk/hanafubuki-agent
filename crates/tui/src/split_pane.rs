// Modified from OpenAI Codex 57a808a392 (Apache-2.0).
//! A split is relative to its body, including when it is nested in a dock.

use ratatui::{
    buffer::Buffer,
    crossterm::event::{KeyEvent, MouseButton, MouseEvent, MouseEventKind},
    layout::{Position, Rect},
    style::Style,
};

use crate::keymap::{self, Action};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Edge {
    Left,
    Right,
}

#[derive(Clone, Copy)]
pub(crate) enum Resize {
    Left,
    Right,
    Equal,
}

impl Resize {
    pub(crate) fn of(key: &KeyEvent) -> Option<Self> {
        [
            (Action::MoveDividerLeft, Self::Left),
            (Action::MoveDividerRight, Self::Right),
            (Action::EqualizePaneWidths, Self::Equal),
        ]
        .into_iter()
        .find_map(|(action, change)| keymap::matches(action, key).then_some(change))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Split {
    pub(crate) left: Rect,
    pub(crate) right: Rect,
    pub(crate) divider: Rect,
    edge: Edge,
    min: u16,
    max: u16,
}

impl Split {
    /// The panel grows from its edge, leaving the other pane the rest.
    pub(crate) fn slide(mut self, fraction: f64) -> Self {
        let left = self.left.x;
        let right = self.right.right();
        let width = match self.edge {
            Edge::Left => self.left.width,
            Edge::Right => self.right.width,
        };
        let visible = (fraction * f64::from(width)).round() as u16;
        if visible == 0 {
            self.divider.width = 0;
        }
        self.divider.x = match self.edge {
            Edge::Left => left + visible,
            Edge::Right => right - visible - self.divider.width,
        };
        self.left.width = self.divider.x - left;
        self.right.x = self.divider.right();
        self.right.width = right - self.right.x;
        self
    }

    fn total(self) -> u16 {
        self.right.right() - self.left.x
    }

    fn width(self) -> u16 {
        match self.edge {
            Edge::Left => self.left.width,
            Edge::Right => self.right.width,
        }
    }
}

/// The last explicit width. A narrow or temporarily clipped frame never
/// replaces it. Only this value outlives a view.
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct PaneWidth(Option<(u16, u16)>);

impl PaneWidth {
    fn preferred(self, total: u16, default: u16) -> u16 {
        self.0.map_or(default, |(previous, width)| {
            (u32::from(total) * u32::from(width) / u32::from(previous)) as u16
        })
    }
}

#[derive(Default, Debug)]
pub(crate) struct Divider {
    pub(crate) width: PaneWidth,
    active: Option<Split>,
    grabbed: Option<u16>,
}

impl Divider {
    /// The caller decides when the secondary information fits beside the list.
    pub(crate) fn split(
        &self,
        area: Rect,
        edge: Edge,
        initial: u16,
        minimum: u16,
        other_minimum: u16,
        gap: u16,
    ) -> Split {
        let available = area.width.saturating_sub(gap);
        let min = minimum.min(available);
        let max = available.saturating_sub(other_minimum).max(min);
        let width = self.width.preferred(area.width, initial).clamp(min, max);
        let left_width = match edge {
            Edge::Left => width,
            Edge::Right => available - width,
        };
        let left = Rect {
            width: left_width,
            ..area
        };
        let divider = Rect::new(left.right(), area.y, gap.min(area.width), area.height);
        let right = Rect::new(divider.right(), area.y, available - left_width, area.height);
        Split {
            left,
            right,
            divider,
            edge,
            min,
            max,
        }
    }

    pub(crate) fn bind(&mut self, split: Option<Split>) {
        self.active = split.filter(|s| !s.divider.is_empty());
        if self.active.is_none() {
            self.grabbed = None;
        }
    }

    pub(crate) fn region(&self) -> Option<Rect> {
        self.active.map(|s| s.divider)
    }

    pub(crate) fn visible(&self) -> bool {
        self.active.is_some()
    }

    pub(crate) fn cancel_drag(&mut self) {
        self.grabbed = None;
    }

    pub(crate) fn dragging(&self) -> bool {
        self.grabbed.is_some()
    }

    fn set(&mut self, track: Split, width: i32) {
        let width = width.clamp(i32::from(track.min), i32::from(track.max)) as u16;
        self.width = PaneWidth(Some((track.total(), width)));
    }

    pub(crate) fn adjust(&mut self, change: Resize) -> bool {
        let Some(track) = self.active else {
            return false;
        };
        let step = if track.edge == Edge::Left { 4 } else { -4 };
        let current = i32::from(
            self.width
                .preferred(track.total(), track.width())
                .clamp(track.min, track.max),
        );
        self.set(
            track,
            match change {
                Resize::Left => current - step,
                Resize::Right => current + step,
                Resize::Equal => i32::from((track.total() - track.divider.width) / 2),
            },
        );
        true
    }

    pub(crate) fn mouse(&mut self, mouse: MouseEvent) -> bool {
        let Some(track) = self.active else {
            return false;
        };
        if let Some(offset) = self.grabbed {
            match mouse.kind {
                MouseEventKind::Drag(MouseButton::Left) | MouseEventKind::Up(MouseButton::Left) => {
                    let x = i32::from(mouse.column) - i32::from(offset);
                    let width = match track.edge {
                        Edge::Left => x - i32::from(track.left.x),
                        Edge::Right => {
                            i32::from(track.right.right()) - x - i32::from(track.divider.width)
                        }
                    };
                    self.set(track, width);
                    if matches!(mouse.kind, MouseEventKind::Up(_)) {
                        self.grabbed = None;
                    }
                }
                _ => {}
            }
            return true;
        }
        if mouse.kind == MouseEventKind::Down(MouseButton::Left)
            && track
                .divider
                .contains(Position::new(mouse.column, mouse.row))
        {
            self.grabbed = Some(mouse.column - track.divider.x);
            return true;
        }
        false
    }
}

pub(crate) fn paint_divider(area: Rect, buf: &mut Buffer, dragging: bool) {
    if area.is_empty() {
        return;
    }
    let style = if dragging {
        Style::new().fg(crate::style::accent_color()).bold()
    } else {
        Style::new().dim()
    };
    for y in area.top()..area.bottom() {
        buf[(area.x + (area.width - 1) / 2, y)]
            .set_symbol("│")
            .set_style(style);
    }
}

#[cfg(test)]
mod tests;
