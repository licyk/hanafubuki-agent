// Modified from OpenAI Codex e03a040551 (Apache-2.0).

use super::TextArea;
use crate::clipboard::reading::{Read, Slot, Trigger};
use std::ops::Range;

/// A pasted path is already visible, whereas clipboard text replaces the
/// selection (or inserts at the caret) only after it has been read.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::bottom_pane) struct Pending {
    pub(in crate::bottom_pane) range: Range<usize>,
    pub(in crate::bottom_pane) slot: Slot,
    pub(in crate::bottom_pane) trigger: Option<Trigger>,
}

impl TextArea {
    pub(in crate::bottom_pane) fn mark_paste(
        &mut self,
        range: Range<usize>,
        trigger: Option<Trigger>,
    ) -> Slot {
        let slot = Slot::default();
        self.pending.push(Pending {
            range,
            slot: slot.clone(),
            trigger,
        });
        slot
    }

    pub(in crate::bottom_pane) fn has_pending_paste(&self) -> bool {
        !self.pending.is_empty()
    }

    pub(in crate::bottom_pane) fn awaiting_clipboard(&self) -> bool {
        self.pending.iter().any(|p| p.trigger.is_some())
    }

    pub(in crate::bottom_pane) fn terminal_paste(&mut self) {
        self.pending.retain(|p| {
            if p.trigger == Some(Trigger::RightClick) {
                p.slot.finish(Ok(Read::Unchanged));
                false
            } else {
                true
            }
        });
    }

    pub(in crate::bottom_pane) fn ready_paste(&mut self) -> Option<Pending> {
        let index = self
            .pending
            .iter()
            .position(|p| p.slot.result().is_some())?;
        Some(self.pending.remove(index))
    }

    pub(in crate::bottom_pane) fn cancel_paste(&mut self) -> bool {
        let had = self.has_pending_paste();
        for pending in self.pending.drain(..) {
            pending.slot.finish(Ok(Read::Unchanged));
        }
        had
    }

    pub(super) fn shift_pastes(&mut self, at: usize, removed: usize, inserted: usize) {
        let end = at + removed;
        self.pending.retain_mut(|p| {
            let range = &mut p.range;
            if range.end <= at {
                return true;
            }
            if range.start >= end {
                range.start = range.start - removed + inserted;
                range.end = range.end - removed + inserted;
                return true;
            }
            false
        });
    }
}
