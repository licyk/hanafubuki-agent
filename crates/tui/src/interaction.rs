//! Activation belongs to the visible target under both ends of a click.
//! A drag leaves its release to the selection or divider that owns it.

use ratatui::{
    crossterm::event::{MouseButton, MouseEvent, MouseEventKind},
    layout::{Position, Rect},
};

#[derive(Debug, Clone)]
pub(crate) struct Press<T>(Option<(MouseButton, Position, T)>);

impl<T> Default for Press<T> {
    fn default() -> Self {
        Self(None)
    }
}

impl<T: PartialEq> Press<T> {
    pub(crate) fn origin(&self) -> Option<Position> {
        self.0.as_ref().map(|(_, pos, _)| *pos)
    }

    pub(crate) fn cancel(&mut self) {
        self.0 = None;
    }

    pub(crate) fn update(&mut self, mouse: MouseEvent, hit: Option<T>) -> Option<T> {
        match mouse.kind {
            MouseEventKind::Down(button) => {
                self.0 = hit.map(|target| (button, Position::new(mouse.column, mouse.row), target))
            }
            MouseEventKind::Up(button) => {
                let (pressed, _, target) = self.0.take()?;
                if button == pressed && hit.as_ref() == Some(&target) {
                    return Some(target);
                }
            }
            MouseEventKind::Moved => {}
            _ => self.cancel(),
        }
        None
    }

    pub(crate) fn click(&mut self, mouse: MouseEvent, hits: &[(Rect, T)]) -> Option<T>
    where
        T: Clone,
    {
        let target = match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) | MouseEventKind::Up(MouseButton::Left) => {
                target_at(hits, Position::new(mouse.column, mouse.row)).cloned()
            }
            _ => None,
        };
        self.update(mouse, target)
    }
}

pub(crate) fn target_at<T>(hits: &[(Rect, T)], pos: Position) -> Option<&T> {
    hits.iter()
        .find_map(|(rect, target)| rect.contains(pos).then_some(target))
}

pub(crate) fn paint_pressed(area: Rect, buf: &mut ratatui::buffer::Buffer) {
    use ratatui::style::Modifier;
    for pos in area.intersection(buf.area).positions() {
        let cell = &mut buf[pos];
        if !cell.modifier.contains(Modifier::REVERSED) {
            cell.modifier.insert(Modifier::BOLD | Modifier::UNDERLINED);
        }
    }
}

#[cfg(test)]
mod tests;
