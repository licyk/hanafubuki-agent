//! Scrollback's tail (the plan's §4.11): the newest entries not yet written
//! into the terminal's scrollback, painted in the inline viewport above the
//! chat as Fullscreen lays them out, with their controls. The tail does not
//! scroll: it is painted from its first row or, when taller than its area,
//! as its last rows under the header of the entry they start in. Only the
//! disclosure's keys (F4) and a click on a control or a header reach it,
//! and it stays at its latest rows whatever they do.
//!
//! The app decides what leaves the tail; this gives the lines it writes: an
//! entry's rows as shown, its control replaced by the transcript key's hint
//! while collapsed and left out once expanded.

use ratatui::crossterm::event::KeyEvent;
use ratatui::style::Stylize;
use ratatui::text::Span;
use std::collections::HashMap;
use std::sync::Weak;

use super::layout::CellPresentation;
use super::*;
use crate::keymap::{self, Action};
use crate::terminal_hyperlinks::HyperlinkLine;

/// One entry of the tail as laid out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TailEntry {
    pub(crate) rows: usize,
    /// It has a control that shows or hides its details.
    pub(crate) control: bool,
    pub(crate) has_web_links: bool,
}

/// Measurements of the tail's entries, reused until a cell or the view
/// changes. It never keeps a layout: the layout cache owns those under its
/// own bounds.
#[derive(Default)]
pub(super) struct TailCache {
    slots: Vec<CachedTailEntry>,
    theme_revision: u64,
    generation: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct TailCondition {
    revision: u64,
    width: u16,
    presentation: CellPresentation,
    hidden: bool,
    animation_tick: Option<u64>,
}

struct CachedTailEntry {
    key: usize,
    source: Weak<dyn HistoryCell>,
    condition: TailCondition,
    entry: TailEntry,
}

impl CachedTailEntry {
    fn matches(
        &self,
        key: usize,
        source: &Weak<dyn HistoryCell>,
        condition: TailCondition,
    ) -> bool {
        self.key == key
            && self.condition == condition
            && self.source.strong_count() > 0
            && self.source.ptr_eq(source)
    }
}

fn cell_key(cell: &Arc<dyn HistoryCell>) -> usize {
    Arc::as_ptr(cell).cast::<()>() as usize
}

impl TranscriptView {
    pub(crate) fn turn_expanded(&self, turn: &crate::history_cell::TurnTools) -> bool {
        turn.active() && self.disclosure.expanded.contains(&turn.id)
    }

    /// Lays the tail's entries out at `width`, the first `separated` from
    /// the lines written above it. Called once a frame, before the tail is
    /// written from or painted.
    pub(crate) fn measure_tail(
        &mut self,
        cells: &[Arc<dyn HistoryCell>],
        width: u16,
        separated: bool,
    ) -> Vec<TailEntry> {
        self.cache.begin_frame();
        self.scrollback_tail = true;
        self.prepare_width(width);
        self.leading_separator = separated;
        let generation = self.cache.generation();
        let theme_revision = crate::render::highlight::syntax_theme_revision();
        if generation != self.tail_cache.generation
            || theme_revision != self.tail_cache.theme_revision
        {
            self.tail_cache.slots.clear();
        }
        self.tail_cache.generation = generation;
        self.tail_cache.theme_revision = theme_revision;
        let previous = std::mem::take(&mut self.tail_cache.slots);
        let aligned = previous.len() == cells.len()
            && previous
                .iter()
                .zip(cells)
                .all(|(slot, cell)| slot.key == cell_key(cell));
        let mut entries = Vec::with_capacity(cells.len());
        if aligned {
            let mut slots = previous;
            for (index, cell) in cells.iter().enumerate() {
                let condition = self.tail_condition(cells, index, cell, width);
                let key = cell_key(cell);
                let source = Arc::downgrade(cell);
                let slot = &mut slots[index];
                if !slot.matches(key, &source, condition) {
                    let entry =
                        self.measure_cell(cell, width, condition.hidden, condition.presentation);
                    *slot = CachedTailEntry {
                        key,
                        source,
                        condition,
                        entry,
                    };
                }
                entries.push(slot.entry);
            }
            self.tail_cache.slots = slots;
            return entries;
        }
        let mut old = previous
            .into_iter()
            .map(|slot| (slot.key, slot))
            .collect::<HashMap<_, _>>();
        let mut slots = Vec::with_capacity(cells.len());
        for (index, cell) in cells.iter().enumerate() {
            let condition = self.tail_condition(cells, index, cell, width);
            let key = cell_key(cell);
            let source = Arc::downgrade(cell);
            let slot = match old.remove(&key) {
                Some(slot) if slot.matches(key, &source, condition) => slot,
                _ => {
                    let entry =
                        self.measure_cell(cell, width, condition.hidden, condition.presentation);
                    CachedTailEntry {
                        key,
                        source,
                        condition,
                        entry,
                    }
                }
            };
            entries.push(slot.entry);
            slots.push(slot);
        }
        self.tail_cache.slots = slots;
        entries
    }

    fn tail_condition(
        &mut self,
        cells: &[Arc<dyn HistoryCell>],
        index: usize,
        cell: &Arc<dyn HistoryCell>,
        width: u16,
    ) -> TailCondition {
        let full_content = self.detailed;
        let (hidden, presentation) = self
            .layout_presentation(cells, index, full_content)
            .expect("tail index is in cells");
        TailCondition {
            revision: cell.revision(),
            width,
            presentation,
            hidden,
            animation_tick: cell.transcript_animation_tick(),
        }
    }

    fn measure_cell(
        &mut self,
        cell: &Arc<dyn HistoryCell>,
        width: u16,
        hidden: bool,
        presentation: CellPresentation,
    ) -> TailEntry {
        if hidden {
            return TailEntry {
                rows: 0,
                control: false,
                has_web_links: false,
            };
        }
        let layout = self.layout_for(cell, width, presentation);
        TailEntry {
            rows: layout.row_count(),
            control: layout.disclosure,
            has_web_links: layout.has_web_links,
        }
    }

    /// The rows of the tail's entry `index` as Scrollback writes them.
    pub(crate) fn tail_lines(
        &mut self,
        cells: &[Arc<dyn HistoryCell>],
        index: usize,
        separated: bool,
    ) -> Vec<HyperlinkLine> {
        self.scrollback_tail = true;
        self.leading_separator = separated;
        let Some(layout) = self.current_layout(cells, index) else {
            return Vec::new();
        };
        let control = layout.disclosure_row();
        let expanded = cells
            .get(index)
            .is_some_and(|cell| self.disclosure.is_expanded(&cell.activity_ids()));
        (0..layout.row_count())
            .filter_map(|row| {
                if Some(row) != control {
                    Some(layout.row_line(row))
                } else {
                    (!expanded).then(|| expand_hint(layout.disclosure_columns().start).into())
                }
            })
            .collect()
    }

    /// Paints the tail laid out by [`Self::measure_tail`] in `area`. `entries`
    /// must match `cells`: Scrollback's `take` keeps them aligned as it removes
    /// what it wrote.
    pub(crate) fn render_tail(
        &mut self,
        area: Rect,
        buf: &mut Buffer,
        cells: &[Arc<dyn HistoryCell>],
        entries: &[TailEntry],
    ) {
        Clear.render(area, buf);
        self.area = area;
        self.visible.clear();
        let height = usize::from(area.height);
        let mut rows = Vec::with_capacity(height);
        for index in (0..cells.len()).rev() {
            let count = entries.get(index).map_or(0, |entry| entry.rows);
            rows.extend(
                (0..count)
                    .rev()
                    .take(height - rows.len())
                    .map(|row| (index, row)),
            );
            if rows.len() == height {
                break;
            }
        }
        rows.reverse();
        if let Some((index, row)) = rows.first_mut() {
            // A manually expanded turn can fill the tail. Keep its disclosure
            // on the first visible row so it can be collapsed again.
            if *index > 0
                && cells[0]
                    .as_any()
                    .downcast_ref::<crate::history_cell::TurnToolsSummary>()
                    .is_some_and(|marker| self.turn_expanded(&marker.0))
            {
                *index = 0;
                *row = self
                    .current_layout(cells, 0)
                    .and_then(|layout| layout.header_row())
                    .unwrap_or(0);
            } else if *row > 0 {
                let header = self
                    .current_layout(cells, *index)
                    .and_then(|layout| layout.header_row())
                    .unwrap_or(0);
                *row = (*row).min(header);
            }
        }
        for ((index, row), y) in rows.into_iter().zip(area.top()..) {
            let Some(layout) = self.current_layout(cells, index) else {
                continue;
            };
            let activity_ids = self.displayed_activity_ids(cells, index);
            let row_area = Rect::new(area.x, y, area.width, 1);
            layout.render(row_area, buf, row);
            self.render_disclosure(&activity_ids, &layout, row, row_area, buf);
            self.visible.push(VisibleRow {
                index,
                row,
                layout,
                key: self.entry_key(cells, index),
                activity_ids,
            });
        }
    }

    pub(crate) fn tail_mouse(
        &mut self,
        cells: &[Arc<dyn HistoryCell>],
        event: ratatui::crossterm::event::MouseEvent,
    ) -> bool {
        let toggled = self.disclosure_mouse(event, cells);
        self.position = Position::Latest;
        toggled
    }

    /// F4 and, while an activity is focused, the keys that move between the
    /// activities and show or hide one; `None` for a key it does not take.
    pub(crate) fn handle_tail_key(
        &mut self,
        key: KeyEvent,
        cells: &[Arc<dyn HistoryCell>],
    ) -> Option<ViewAction> {
        let action = self.handle_disclosure_key(key, cells);
        self.position = Position::Latest;
        action
    }
}

/// What a written entry with more to show ends with, at its control's
/// indent.
fn expand_hint(indent: u16) -> Line<'static> {
    let mut spans = vec![Span::from(" ".repeat(usize::from(indent)))];
    match keymap::hint(Action::OpenTranscript) {
        Some(key) => {
            spans.push(key.into());
            spans.push(" to expand".into());
        }
        None => spans.push("expand in the transcript".into()),
    }
    Line::from(spans).dim()
}

#[cfg(test)]
mod tests;
