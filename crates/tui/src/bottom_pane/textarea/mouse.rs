// Modified from OpenAI Codex e03a040551 (Apache-2.0).

use super::{TextArea, TextAreaState};
use crate::text_selection::{click_count, SelectionUnit};
use ratatui::{
    crossterm::event::{MouseButton, MouseEvent, MouseEventKind},
    layout::Rect,
};
use std::{ops::Range, time::Instant};
use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

#[derive(Debug, Default)]
pub(super) struct MouseState {
    pub(super) range: Option<Range<usize>>,
    pub(super) scrolled: bool,
    last_click: Option<(Instant, u16, u16, u8)>,
    drag: Option<(SelectionUnit, Range<usize>)>,
}

impl MouseState {
    pub(super) fn snapshot(&self) -> Self {
        Self {
            range: self.range.clone(),
            ..Default::default()
        }
    }
}

impl TextArea {
    pub(in crate::bottom_pane) fn dragging(&self) -> bool {
        self.mouse.drag.is_some()
    }

    pub(in crate::bottom_pane) fn cancel_drag(&mut self) {
        self.mouse.drag = None;
    }

    pub(in crate::bottom_pane) fn selected(&self) -> Option<Range<usize>> {
        self.mouse.range.clone()
    }

    pub(in crate::bottom_pane) fn clear_selection(&mut self) -> bool {
        self.mouse.drag = None;
        self.mouse.last_click = None;
        self.mouse.range.take().is_some()
    }

    pub(in crate::bottom_pane) fn mouse_input(
        &mut self,
        area: Rect,
        state: &mut TextAreaState,
        event: MouseEvent,
        rows: usize,
    ) -> bool {
        use MouseEventKind::{Down, Drag, ScrollDown, ScrollUp, Up};
        let inside = area.contains((event.column, event.row).into());
        if area.is_empty() {
            return false;
        }
        let (pos, end) = match event.kind {
            ScrollDown | ScrollUp if inside => {
                let lines = self.wrapped_lines(area.width);
                let current = self.effective_scroll(area.height, &lines, state.scroll);
                state.scroll = if event.kind == ScrollUp {
                    current.saturating_sub(rows)
                } else {
                    current
                        .saturating_add(rows)
                        .min(lines.len().saturating_sub(usize::from(area.height)))
                };
                drop(lines);
                self.mouse.scrolled = true;
                return true;
            }
            Down(MouseButton::Left) if inside && event.modifiers.is_empty() => {
                self.mouse_position(area, event, state.scroll)
            }
            Drag(MouseButton::Left) | Up(MouseButton::Left) if self.mouse.drag.is_some() => {
                self.mouse_position(area, event, state.scroll)
            }
            _ => return false,
        };
        let origin = self.mouse.drag.take();
        let down = matches!(event.kind, Down(_));
        let unit = if down {
            let clicks = click_count(&mut self.mouse.last_click, event.column, event.row);
            SelectionUnit::from_clicks(if pos == end { 1 } else { clicks })
        } else if let Some((unit, _)) = &origin {
            *unit
        } else {
            return false;
        };
        let range = match unit {
            SelectionUnit::Character => {
                let pos = self.clamp_pos_to_nearest_boundary(pos);
                pos..pos
            }
            SelectionUnit::Word => self
                .elements
                .iter()
                .find(|e| e.range.contains(&pos))
                .map(|e| e.range.clone())
                .unwrap_or_else(|| {
                    self.expand_range_to_element_boundaries(unit.range(&self.text, pos))
                }),
            SelectionUnit::Line => {
                self.expand_range_to_element_boundaries(unit.range(&self.text, pos))
            }
        };
        let origin = origin
            .filter(|_| !down)
            .map_or_else(|| range.clone(), |(_, range)| range);
        self.cursor_pos = if range.start < origin.start {
            range.start
        } else {
            range.end
        };
        self.preferred_col = None;
        self.mouse.scrolled = false;
        let full = range.start.min(origin.start)..range.end.max(origin.end);
        self.mouse.range = (!full.is_empty()).then_some(full);
        if !matches!(event.kind, Up(_)) {
            self.mouse.drag = Some((unit, origin));
        }
        true
    }

    fn mouse_position(&self, area: Rect, event: MouseEvent, scroll: usize) -> (usize, usize) {
        let lines = self.wrapped_lines(area.width);
        let row = event.row.saturating_sub(area.y).min(area.height - 1);
        let Some(line) = lines
            .get(scroll + usize::from(row))
            .or_else(|| lines.last())
        else {
            return (0, 0);
        };
        let end = line.end.saturating_sub(1).max(line.start);
        let column = usize::from(event.column.saturating_sub(area.x));
        let mut width = 0;
        for (offset, g) in self.text[line.start..end].grapheme_indices(true) {
            width += g.width();
            if width > column {
                return (line.start + offset, end);
            }
        }
        (end, end)
    }
}
