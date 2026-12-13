// Modified from OpenAI Codex e03a040551 (Apache-2.0).
//! Hover uses the targets in the painted frame, including OSC 8 link fragments.
use super::Tui;
use crate::terminal_hyperlinks::osc8_parts;
use ratatui::backend::Backend;
use ratatui::buffer::{Buffer, CellDiffOption, CellWidth};
use ratatui::crossterm::event::{MouseEvent, MouseEventKind};
use ratatui::layout::{Position, Rect};
use ratatui::style::{Color, Modifier};
use std::io::{self, Write};

#[derive(Default)]
pub(super) struct Hover {
    pointer: Option<Position>,
    pressed: bool,
    pub(super) suppress_links: bool,
    pub(super) targets: Vec<Rect>,
}

impl<B: Backend<Error = io::Error> + Write> Tui<B> {
    pub(crate) fn observe_hover(&mut self, mouse: MouseEvent) -> bool {
        let pointer = (!matches!(mouse.kind, MouseEventKind::Drag(_)))
            .then_some(Position::new(mouse.column, mouse.row));
        let pressed = match mouse.kind {
            MouseEventKind::Down(_) => true,
            MouseEventKind::Moved => self.hover.pressed,
            _ => false,
        };
        let changed = std::mem::replace(&mut self.hover.pressed, pressed) != pressed;
        if !changed && self.hover.pointer == pointer {
            return false;
        }
        let buffer = self.terminal.previous_buffer();
        let old = self.hover.area(buffer);
        self.hover.pointer = pointer;
        (changed && old.is_some()) || old != self.hover.area(buffer)
    }
}

impl Hover {
    fn area(&self, buf: &Buffer) -> Option<Rect> {
        let point = self.pointer.filter(|p| buf.area.contains(*p))?;
        self.targets
            .iter()
            .find(|rect| rect.contains(point))
            .copied()
            .or_else(|| {
                (!self.suppress_links)
                    .then(|| painted_link_area(buf, point))
                    .flatten()
            })
    }

    pub(super) fn paint(&self, buf: &mut Buffer) {
        let Some(area) = self.area(buf) else { return };
        if self.pressed {
            crate::interaction::paint_pressed(area, buf);
        }
        let accent = crate::style::accent_color();
        for point in area.intersection(buf.area).positions() {
            let cell = &mut buf[point];
            if cell.modifier.contains(Modifier::REVERSED) {
                continue;
            }
            cell.modifier.remove(Modifier::DIM);
            if accent == Color::Reset {
                cell.modifier.insert(Modifier::REVERSED);
            } else {
                cell.set_fg(if cell.fg == accent || cell.bg == accent {
                    Color::Reset
                } else {
                    accent
                });
            }
        }
    }
}

fn painted_link_area(buf: &Buffer, point: Position) -> Option<Rect> {
    let mut x = buf.area.x;
    let mut start = x;
    let mut destination = None;
    while x < buf.area.right() {
        let cell = &buf[(x, point.y)];
        let link = if cell.diff_option == CellDiffOption::Skip {
            destination
        } else {
            osc8_parts(cell.symbol()).map(|(url, _)| url)
        };
        if link != destination {
            if x > point.x {
                break;
            }
            start = x;
            destination = link;
        }
        x = x
            .saturating_add(cell.cell_width().max(1))
            .min(buf.area.right());
    }
    destination.map(|_| Rect::new(start, point.y, x - start, 1))
}
