//! An entry that changes in place: the chat keeps a handle to it and
//! changes it as its activity goes on, and the transcript shows the same
//! entry from its start. Each change raises its revision, so a layout of an
//! earlier revision is not reused.

use std::sync::Arc;

use parking_lot::{MappedRwLockReadGuard, RwLock, RwLockReadGuard};
use ratatui::text::Line;

use super::{ActivityDisclosure, HistoryCell, HistoryRenderMode, StreamId};
use crate::terminal_hyperlinks::HyperlinkLine;

#[derive(Debug)]
pub(crate) struct LiveCell<C> {
    state: RwLock<Revised<C>>,
}

#[derive(Debug)]
struct Revised<C> {
    cell: C,
    revision: u64,
}

impl<C: HistoryCell> LiveCell<C> {
    pub(crate) fn new(cell: C) -> Arc<Self> {
        Arc::new(Self::from_cell(cell))
    }

    pub(crate) fn from_cell(cell: C) -> Self {
        Self {
            state: RwLock::new(Revised { cell, revision: 0 }),
        }
    }

    /// Changes the cell under a new revision.
    pub(crate) fn update<R>(&self, change: impl FnOnce(&mut C) -> R) -> R {
        let mut state = self.state.write();
        // Raised first: a change a panic leaves halfway is laid out anew.
        state.revision = state.revision.wrapping_add(1);
        change(&mut state.cell)
    }

    pub(crate) fn cell(&self) -> MappedRwLockReadGuard<'_, C> {
        RwLockReadGuard::map(self.state.read(), |state| &state.cell)
    }
}

impl<C: HistoryCell> HistoryCell for LiveCell<C> {
    fn thread_targets(&self) -> Vec<hanafubuki_agent_contracts::AgentThreadTarget> {
        self.cell().thread_targets()
    }

    fn tool_turn(&self) -> Option<Arc<super::TurnTools>> {
        self.cell().tool_turn()
    }
    fn display_lines(&self, width: u16) -> Vec<Line<'static>> {
        self.cell().display_lines(width)
    }

    fn raw_lines(&self) -> Vec<Line<'static>> {
        self.cell().raw_lines()
    }

    fn display_lines_for_mode(&self, width: u16, mode: HistoryRenderMode) -> Vec<Line<'static>> {
        self.cell().display_lines_for_mode(width, mode)
    }

    fn desired_height(&self, width: u16) -> u16 {
        self.cell().desired_height(width)
    }

    fn transcript_lines(&self, width: u16) -> Vec<Line<'static>> {
        self.cell().transcript_lines(width)
    }

    fn compact_lines(&self, width: u16) -> Vec<Line<'static>> {
        self.cell().compact_lines(width)
    }

    fn expanded_lines(&self, width: u16) -> Vec<Line<'static>> {
        self.cell().expanded_lines(width)
    }

    fn retained_lines(&self, width: u16, detailed: bool) -> Vec<Line<'static>> {
        self.cell().retained_lines(width, detailed)
    }

    fn display_hyperlink_lines(&self, width: u16) -> Vec<HyperlinkLine> {
        self.cell().display_hyperlink_lines(width)
    }

    fn transcript_hyperlink_lines(&self, width: u16) -> Vec<HyperlinkLine> {
        self.cell().transcript_hyperlink_lines(width)
    }

    fn compact_hyperlink_lines(&self, width: u16) -> Vec<HyperlinkLine> {
        self.cell().compact_hyperlink_lines(width)
    }

    fn retained_hyperlink_lines(&self, width: u16, detailed: bool) -> Vec<HyperlinkLine> {
        self.cell().retained_hyperlink_lines(width, detailed)
    }

    fn open_tool_group(
        &self,
        width: u16,
        expanded: &std::collections::HashSet<String>,
    ) -> Option<super::ToolGroupLines> {
        self.cell().open_tool_group(width, expanded)
    }

    fn activity_ids(&self) -> Vec<String> {
        self.cell().activity_ids()
    }

    fn activity_disclosure(&self, width: u16) -> Option<ActivityDisclosure> {
        self.cell().activity_disclosure(width)
    }

    fn copy_source(&self) -> Option<String> {
        self.cell().copy_source()
    }

    fn revision(&self) -> u64 {
        let state = self.state.read();
        state.revision.wrapping_add(state.cell.content_revision())
    }

    fn content_revision(&self) -> u64 {
        self.state.read().cell.content_revision()
    }

    fn transcript_animation_tick(&self) -> Option<u64> {
        self.cell().transcript_animation_tick()
    }

    fn is_stream_continuation(&self) -> bool {
        self.cell().is_stream_continuation()
    }

    fn stream_id(&self) -> Option<StreamId> {
        self.cell().stream_id()
    }
}
