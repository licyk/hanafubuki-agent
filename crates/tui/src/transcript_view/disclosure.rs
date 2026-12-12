// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! The disclosure of an activity's details in the compact presentation,
//! keyed by the activities' stable identities and apart from selection.
//! F4 focuses the latest visible activity; the list keys then move between
//! activities and Enter shows or hides the focused one's details. A press
//! on an activity's control row toggles it too, and so does a click on its
//! header row: a press and a release on the same cell of the same header,
//! so a drag that starts on a header still selects. The thinking shortcut toggles every
//! thinking at once. Copying and search read the full text whatever is
//! disclosed. A live entry keeps its disclosure as it changes, through its
//! completion.

use std::collections::HashSet;

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::style::{Modifier, Style};

use super::*;
use crate::history_cell::THINKING_ACTIVITY;
use crate::key_hint::normalize_key_parts;
use crate::keymap::{self, Action};
use crate::style::accent_color;

/// How many activities a page key moves the focus.
const PAGE_ACTIVITIES: usize = 5;

#[derive(Default)]
pub(super) struct Disclosure {
    pub(super) expanded: HashSet<String>,
    pub(super) members: HashSet<String>,
    focused_member: Option<String>,
    pub(super) focused: Option<Vec<String>>,
    /// A press on a header, which toggles its entry when released there.
    pressed_header: Option<HeaderPress>,
}

#[derive(PartialEq)]
struct HeaderPress {
    column: u16,
    row: u16,
    activity_ids: Arc<[String]>,
    member: Option<String>,
}

impl Disclosure {
    pub(super) fn is_expanded(&self, ids: &[String]) -> bool {
        ids.iter().any(|id| self.expanded.contains(id))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ListAction {
    MoveUp,
    MoveDown,
    MoveLeft,
    MoveRight,
    PageUp,
    PageDown,
    JumpTop,
    JumpBottom,
    Accept,
    Cancel,
}

impl ListAction {
    /// Codex's default list keys.
    fn for_key(key: KeyEvent) -> Option<Self> {
        let action =
            match normalize_key_parts(key.code, key.modifiers) {
                (KeyCode::Up | KeyCode::Char('k'), KeyModifiers::NONE)
                | (KeyCode::Char('p' | 'k'), KeyModifiers::CONTROL) => Self::MoveUp,
                (KeyCode::Down | KeyCode::Char('j'), KeyModifiers::NONE)
                | (KeyCode::Char('n' | 'j'), KeyModifiers::CONTROL) => Self::MoveDown,
                (KeyCode::Left, KeyModifiers::NONE)
                | (KeyCode::Char('h'), KeyModifiers::CONTROL) => Self::MoveLeft,
                (KeyCode::Right, KeyModifiers::NONE)
                | (KeyCode::Char('l'), KeyModifiers::CONTROL) => Self::MoveRight,
                (KeyCode::PageUp, KeyModifiers::NONE)
                | (KeyCode::Char('b'), KeyModifiers::CONTROL) => Self::PageUp,
                (KeyCode::PageDown, KeyModifiers::NONE)
                | (KeyCode::Char('f'), KeyModifiers::CONTROL) => Self::PageDown,
                (KeyCode::Home, KeyModifiers::NONE) => Self::JumpTop,
                (KeyCode::End, KeyModifiers::NONE) => Self::JumpBottom,
                (KeyCode::Enter, KeyModifiers::NONE) => Self::Accept,
                (KeyCode::Esc, KeyModifiers::NONE) => Self::Cancel,
                _ => return None,
            };
        Some(action)
    }
}

impl TranscriptView {
    pub(crate) fn is_activity_focused(&self) -> bool {
        self.disclosure.focused.is_some() && !self.detailed && self.mode == HistoryRenderMode::Rich
    }

    pub(crate) fn collect_hover_targets(&self, targets: &mut Vec<Rect>, file_links: bool) {
        if self.is_select_mode() {
            return;
        }
        for (y, visible) in (self.area.y..self.area.bottom()).zip(&self.visible) {
            let layout = &visible.layout;
            let row = visible.row;
            let mut add = |columns: std::ops::Range<u16>| {
                if !columns.is_empty() {
                    targets.push(Rect::new(
                        self.area.x + columns.start,
                        y,
                        columns.end - columns.start,
                        1,
                    ));
                }
            };
            if file_links {
                layout.file_link_columns(row).for_each(&mut add);
            }
            if layout.disclosure {
                if layout.disclosure_row() == Some(row) {
                    add(layout.disclosure_columns());
                } else if layout.header_row() == Some(row) || layout.member_header(row).is_some() {
                    add(layout.text_columns(row));
                }
            }
        }
    }

    pub(crate) fn clear_activity_focus(&mut self) {
        self.disclosure.focused = None;
        self.disclosure.focused_member = None;
    }

    pub(super) fn tool_hidden(&self, cell: &dyn HistoryCell) -> bool {
        cell.tool_turn()
            .is_some_and(|turn| turn.active() && !self.disclosure.expanded.contains(&turn.id))
    }

    fn activity_ids(&self, cells: &[Arc<dyn HistoryCell>], index: usize) -> Vec<String> {
        cells
            .get(index)
            .filter(|cell| !self.tool_hidden(cell.as_ref()))
            .map(|cell| cell.activity_ids())
            .unwrap_or_default()
    }

    /// The identities of the revision on display, which a pinned revision
    /// keeps.
    pub(super) fn displayed_activity_ids(
        &self,
        cells: &[Arc<dyn HistoryCell>],
        index: usize,
    ) -> Arc<[String]> {
        let key = cells.get(index).map_or(EntryKey::End, EntryKey::cell);
        self.snapshot()
            .and_then(|snapshot| snapshot.activities.get(&key))
            .cloned()
            .unwrap_or_else(|| self.activity_ids(cells, index).into())
    }

    /// Emphasises the focused activity: its control row, else its first
    /// row.
    pub(super) fn render_disclosure(
        &self,
        ids: &[String],
        layout: &TextLayout,
        row: usize,
        area: Rect,
        buf: &mut Buffer,
    ) {
        let focused = self
            .disclosure
            .focused
            .as_ref()
            .is_some_and(|focused| ids.iter().any(|id| focused.contains(id)));
        if !focused || !layout.disclosure {
            return;
        }
        let style = Style::default().bold().remove_modifier(Modifier::DIM);
        let (columns, style) = match &self.disclosure.focused_member {
            Some(member) if layout.member_header(row) == Some(member.as_str()) => {
                (layout.text_columns(row), style.fg(accent_color()))
            }
            None if layout.disclosure_row() == Some(row) => {
                (layout.disclosure_columns(), style.fg(accent_color()))
            }
            None if layout.header_row() == Some(row) => (layout.text_columns(row), style),
            _ => return,
        };
        buf.set_style(
            Rect::new(
                area.x + columns.start,
                area.y,
                columns.end - columns.start,
                1,
            ),
            style,
        );
    }

    /// Toggles the activity whose control row is under the pointer;
    /// `false` when there is none.
    pub(super) fn toggle_disclosure_at(
        &mut self,
        cells: &[Arc<dyn HistoryCell>],
        column: u16,
        row: u16,
    ) -> bool {
        if self.detailed || self.mode != HistoryRenderMode::Rich {
            return false;
        }
        let Some(visible) = row
            .checked_sub(self.area.y)
            .and_then(|row| self.visible.get(usize::from(row)))
        else {
            return false;
        };
        let on_control = visible.layout.disclosure_row() == Some(visible.row)
            && column
                .checked_sub(self.area.x)
                .is_some_and(|column| visible.layout.disclosure_columns().contains(&column));
        if !on_control {
            return false;
        }
        let Some(index) = self.canonical_activity_index(cells, &visible.activity_ids) else {
            return false;
        };
        self.toggle_activity(cells, index);
        true
    }

    /// A left press that toggled no control: on the header row of an
    /// entry with a control, it is kept until the release.
    pub(super) fn press_header_at(&mut self, column: u16, row: u16) {
        self.disclosure.pressed_header = self.header_at(column, row);
    }

    /// A left release: toggles the entry whose header was pressed on the
    /// same cell, when that cell still shows its header; `false` otherwise.
    pub(super) fn release_header_at(
        &mut self,
        cells: &[Arc<dyn HistoryCell>],
        column: u16,
        row: u16,
    ) -> bool {
        let Some(press) = self.disclosure.pressed_header.take() else {
            return false;
        };
        if self.header_at(column, row).as_ref() != Some(&press) {
            return false;
        }
        let Some(index) = self.canonical_activity_index(cells, &press.activity_ids) else {
            return false;
        };
        if let Some(id) = press.member {
            self.disclosure.focused = Some(press.activity_ids.to_vec());
            self.toggle_member(cells, index, &id);
            self.disclosure.focused_member = Some(id);
        } else {
            self.toggle_activity(cells, index);
        }
        true
    }

    pub(super) fn cancel_header_press(&mut self) {
        self.disclosure.pressed_header = None;
    }

    /// The activities of the entry whose header row, with a control, is at
    /// the cell.
    fn header_at(&self, column: u16, row: u16) -> Option<HeaderPress> {
        if self.detailed || self.mode != HistoryRenderMode::Rich {
            return None;
        }
        if !self
            .area
            .contains(ratatui::layout::Position::new(column, row))
        {
            return None;
        }
        let visible = self.visible.get(usize::from(row - self.area.y))?;
        let member = visible.layout.member_header(visible.row);
        (visible.layout.disclosure
            && (member.is_some() || visible.layout.header_row() == Some(visible.row)))
        .then(|| HeaderPress {
            column,
            row,
            activity_ids: Arc::clone(&visible.activity_ids),
            member: member.map(str::to_owned),
        })
    }

    pub(super) fn handle_disclosure_key(
        &mut self,
        key: KeyEvent,
        cells: &[Arc<dyn HistoryCell>],
    ) -> Option<ViewAction> {
        if self.detailed || self.mode != HistoryRenderMode::Rich || self.is_search_editing() {
            return None;
        }
        if keymap::matches(Action::FocusActivity, &key) {
            if self.is_activity_focused() {
                self.clear_activity_focus();
            } else {
                self.focus_latest_activity(cells);
            }
            return Some(ViewAction::Changed);
        }
        let focused = self
            .disclosure
            .focused
            .as_ref()
            .and_then(|ids| self.canonical_activity_index(cells, ids));
        let Some(focused) = focused else {
            self.clear_activity_focus();
            return None;
        };
        let Some(action) = ListAction::for_key(key) else {
            // Typing goes back to the composer: activity navigation never
            // edits text.
            self.clear_activity_focus();
            return None;
        };
        if self.navigate_member(cells, focused, action) {
            return Some(ViewAction::Changed);
        }
        match action {
            ListAction::Cancel => self.clear_activity_focus(),
            ListAction::Accept => self.toggle_activity(cells, focused),
            ListAction::MoveLeft | ListAction::MoveRight => {
                let ids = self.activity_ids(cells, focused);
                let expanded = self.disclosure.is_expanded(&ids)
                    || self.is_search_expanded(self.entry_key(cells, focused));
                if expanded != (action == ListAction::MoveRight) {
                    self.toggle_activity(cells, focused);
                }
            }
            _ => self.move_activity_focus(cells, focused, action),
        }
        Some(ViewAction::Changed)
    }

    fn focus_latest_activity(&mut self, cells: &[Arc<dyn HistoryCell>]) {
        self.end_selection(cells);
        let visible = self
            .visible
            .iter()
            .rev()
            .find_map(|row| self.canonical_activity_index(cells, &row.activity_ids));
        for index in visible.into_iter().chain((0..cells.len()).rev()) {
            if !self.activity_ids(cells, index).is_empty() && self.focus_activity(cells, index) {
                break;
            }
        }
    }

    fn move_activity_focus(
        &mut self,
        cells: &[Arc<dyn HistoryCell>],
        focused: usize,
        action: ListAction,
    ) {
        let (mut range, backwards, steps) = match action {
            ListAction::MoveUp => (0..focused, true, 1),
            ListAction::PageUp => (0..focused, true, PAGE_ACTIVITIES),
            ListAction::JumpTop => (0..cells.len(), false, 1),
            ListAction::MoveDown => (focused + 1..cells.len(), false, 1),
            ListAction::PageDown => (focused + 1..cells.len(), false, PAGE_ACTIVITIES),
            _ => (0..cells.len(), true, 1),
        };
        let mut next = focused;
        for _ in 0..steps {
            let candidate = if backwards {
                range
                    .by_ref()
                    .rev()
                    .find(|index| !self.activity_ids(cells, *index).is_empty())
            } else {
                range
                    .by_ref()
                    .find(|index| !self.activity_ids(cells, *index).is_empty())
            };
            let Some(index) = candidate else { break };
            next = index;
        }
        while !self.focus_activity(cells, next) {
            let candidate = if backwards {
                range.next_back()
            } else {
                range.next()
            };
            let Some(index) = candidate else { break };
            next = index;
        }
    }

    /// The entry showing one of the activities: a visible unchanged one
    /// first, else the first in the transcript.
    pub(super) fn canonical_activity_index(
        &self,
        cells: &[Arc<dyn HistoryCell>],
        ids: &[String],
    ) -> Option<usize> {
        if ids.is_empty() {
            return None;
        }
        let shares_id = |index: usize| {
            self.activity_ids(cells, index)
                .iter()
                .any(|id| ids.contains(id))
        };
        if let Some(row) = self.visible.iter().find(|row| {
            row.activity_ids.iter().any(|id| ids.contains(id))
                && cells.get(row.index).map(EntryKey::cell) == Some(row.key)
                && shares_id(row.index)
        }) {
            return Some(row.index);
        }
        (0..cells.len()).find(|index| shares_id(*index))
    }

    fn focus_activity(&mut self, cells: &[Arc<dyn HistoryCell>], index: usize) -> bool {
        if self
            .current_layout(cells, index)
            .is_none_or(|layout| !layout.disclosure)
        {
            return false;
        }
        let ids = self.activity_ids(cells, index);
        let header_visible = self.visible.iter().any(|row| {
            row.layout.disclosure
                && row.activity_ids.iter().any(|id| ids.contains(id))
                && row.layout.header_row() == Some(row.row)
        });
        self.disclosure.focused_member = None;
        self.disclosure.focused = Some(ids);
        if !header_visible {
            self.jump_to_entry(cells, index);
        }
        true
    }

    fn toggle_member(&mut self, cells: &[Arc<dyn HistoryCell>], index: usize, id: &str) {
        let anchor = self.disclosure_anchor(cells, |_| false, index);
        self.end_selection(cells);
        self.release_live_reading();
        if !self.disclosure.members.remove(id) {
            self.disclosure.members.insert(id.to_owned());
        }
        self.position = Position::Reading(anchor);
        self.cache.clear();
    }

    fn navigate_member(
        &mut self,
        cells: &[Arc<dyn HistoryCell>],
        index: usize,
        action: ListAction,
    ) -> bool {
        if let Some(id) = self.disclosure.focused_member.clone() {
            let expanded = self.disclosure.members.contains(&id);
            match action {
                ListAction::Accept | ListAction::MoveRight | ListAction::MoveLeft => {
                    if action == ListAction::Accept || expanded != (action == ListAction::MoveRight)
                    {
                        self.toggle_member(cells, index, &id);
                    } else if action == ListAction::MoveLeft {
                        self.focus_activity(cells, index);
                    }
                    return true;
                }
                _ => {}
            }
        }
        if !matches!(action, ListAction::MoveUp | ListAction::MoveDown) {
            return false;
        }
        let Some(layout) = self.current_layout(cells, index) else {
            return false;
        };
        let current = self.disclosure.focused_member.as_ref().and_then(|id| {
            layout
                .member_headers
                .iter()
                .find(|(_, member)| *member == id)
                .map(|(offset, _)| *offset)
        });
        let next = match (action, current) {
            (ListAction::MoveDown, Some(at)) => layout.member_headers.range(at + 1..).next(),
            (ListAction::MoveDown, None) => layout.member_headers.first_key_value(),
            (ListAction::MoveUp, Some(at)) => layout.member_headers.range(..at).next_back(),
            _ => return false,
        };
        let Some((&offset, id)) = next else {
            if action == ListAction::MoveUp && current.is_some() {
                return self.focus_activity(cells, index);
            }
            return false;
        };
        self.disclosure.focused_member = Some(id.clone());
        if !self
            .visible
            .iter()
            .any(|r| r.index == index && r.layout.member_header(r.row) == Some(id))
        {
            self.jump_to_entry(cells, index);
            if let Position::Reading(anchor) = &mut self.position {
                anchor.offset = offset;
            }
        }
        true
    }

    fn toggle_activity(&mut self, cells: &[Arc<dyn HistoryCell>], index: usize) {
        let ids = self.activity_ids(cells, index);
        if ids.is_empty() {
            return;
        }
        let key = self.entry_key(cells, index);
        let matched = self.is_search_expanded(key);
        let anchor = self.disclosure_anchor(cells, |top| top == index, index);
        self.end_selection(cells);
        if self.search.has_active_query() && !matched {
            if let Some(snapshot) = &mut self.held_reading {
                snapshot.pinned.remove(&key);
            }
        } else {
            self.release_live_reading();
        }
        if matched || self.disclosure.is_expanded(&ids) {
            if let Some(layout) = self.current_layout(cells, index) {
                for member in layout.member_headers.values() {
                    self.disclosure.members.remove(member);
                }
            }
            self.disclosure.expanded.retain(|id| !ids.contains(id));
        } else {
            self.disclosure.expanded.extend(ids.iter().cloned());
        }
        self.disclosure.focused_member = None;
        self.disclosure.focused = Some(ids);
        self.position = Position::Reading(anchor);
        self.cache.clear();
        if matched {
            self.invalidate_held_search();
        }
    }

    /// Expands every thinking among `cells`, or collapses them all
    /// when all are expanded; `false` when there is none. A reader keeps
    /// the entry at the top of the view; following stays following.
    pub(crate) fn toggle_thinking(&mut self, cells: &[Arc<dyn HistoryCell>]) -> bool {
        let thinking = |cell: &Arc<dyn HistoryCell>| {
            cell.activity_ids()
                .into_iter()
                .filter(|id| id.starts_with(THINKING_ACTIVITY))
                .collect::<Vec<_>>()
        };
        let ids: Vec<String> = cells.iter().flat_map(thinking).collect();
        if ids.is_empty() {
            return false;
        }
        let anchor = self.disclosure_anchor(
            cells,
            |top| {
                cells
                    .get(top)
                    .is_some_and(|cell| !thinking(cell).is_empty())
            },
            0,
        );
        self.end_selection(cells);
        self.release_live_reading();
        if ids.iter().all(|id| self.disclosure.expanded.contains(id)) {
            self.disclosure
                .expanded
                .retain(|id| !id.starts_with(THINKING_ACTIVITY));
        } else {
            self.disclosure.expanded.extend(ids);
            for cell in cells.iter().filter(|cell| !thinking(cell).is_empty()) {
                if let Some(turn) = cell.tool_turn().filter(|turn| turn.active()) {
                    self.disclosure.expanded.insert(turn.id.clone());
                }
            }
        }
        if !self.is_following() {
            self.position = Position::Reading(anchor);
        }
        self.cache.clear();
        true
    }

    /// Where a reader stays across a change of disclosure: the entry at the
    /// top of the view, at the same text unless the change `toggles` it
    /// past its header (then at its start, its offsets changing); else
    /// `fallback`'s start. So an entry toggled with its header in view
    /// keeps the header on its row.
    fn disclosure_anchor(
        &self,
        cells: &[Arc<dyn HistoryCell>],
        toggles: impl Fn(usize) -> bool,
        fallback: usize,
    ) -> Anchor {
        let previous_top = self.visible.first().map(|visible| {
            let offset = visible.layout.position_at(visible.row, 0);
            (
                visible.key,
                Arc::clone(&visible.activity_ids),
                offset,
                visible.layout.row_for_offset(offset) as isize - visible.row as isize,
                visible
                    .layout
                    .header_row()
                    .is_some_and(|header| visible.row <= header),
            )
        });
        // Offsets hold only in an unchanged cell, and in a toggled one up
        // to its header, which both its forms share; an entry found by its
        // activities is anchored at its first row.
        previous_top
            .and_then(|(top_key, top_ids, offset, row_bias, above_header)| {
                let unchanged = cells
                    .iter()
                    .position(|cell| EntryKey::cell(cell) == top_key);
                let top = unchanged.or_else(|| self.canonical_activity_index(cells, &top_ids))?;
                let preserve_offset = unchanged.is_some() && (above_header || !toggles(top));
                Some(Anchor {
                    key: cells.get(top).map_or(EntryKey::End, EntryKey::cell),
                    index: top,
                    offset: if preserve_offset { offset } else { 0 },
                    row_bias: if preserve_offset { row_bias } else { 0 },
                })
            })
            .unwrap_or(Anchor {
                key: cells.get(fallback).map_or(EntryKey::End, EntryKey::cell),
                index: fallback,
                offset: 0,
                row_bias: 0,
            })
    }
}

#[cfg(test)]
mod tests;
