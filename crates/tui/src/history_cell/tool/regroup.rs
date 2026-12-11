//! Rebuild the visible runs after a display preference changes. Projected entries
//! share the calls that live receipts update, including their output spool.
use super::{ToolCallCell, ToolGroup};
use crate::history_cell::{HistoryCell, LiveCell};
use std::sync::Arc;

impl ToolCallCell {
    pub(crate) fn join_page_boundary(
        older: &mut Vec<Arc<dyn HistoryCell>>,
        newer: Option<&Arc<dyn HistoryCell>>,
    ) {
        let Some(first) = newer.and_then(|e| e.as_any().downcast_ref::<LiveCell<ToolCallCell>>())
        else {
            return;
        };
        let Some(last) = older
            .last()
            .and_then(|e| e.as_any().downcast_ref::<LiveCell<ToolCallCell>>())
        else {
            return;
        };
        let left = last.cell();
        if !left.compact || left.turn.is_none() {
            return;
        }
        {
            let right = first.cell();
            if left.group().is_none()
                || left.group() != right.group()
                || !left
                    .turn
                    .as_ref()
                    .zip(right.turn.as_ref())
                    .is_some_and(|(a, b)| Arc::ptr_eq(a, b))
            {
                return;
            }
        }
        first.update(|right| {
            right.calls.splice(..0, left.calls.iter().cloned());
        });
        drop(left);
        older.pop();
    }

    pub(crate) fn shares_members(&self, other: &Self) -> bool {
        self.calls
            .iter()
            .any(|a| other.calls.iter().any(|b| Arc::ptr_eq(a, b)))
    }
}

pub(crate) fn regroup_tools(
    cells: &[Arc<dyn HistoryCell>],
    compact: bool,
) -> Vec<Arc<dyn HistoryCell>> {
    let mut rows: Vec<Arc<dyn HistoryCell>> = Vec::with_capacity(cells.len());
    let mut run: Option<(ToolGroup, ToolCallCell)> = None;
    for entry in cells {
        let live = entry
            .as_any()
            .downcast_ref::<LiveCell<ToolCallCell>>()
            .map(LiveCell::cell);
        let Some(source) = live
            .as_deref()
            .or_else(|| entry.as_any().downcast_ref::<ToolCallCell>())
        else {
            if let Some((_, group)) = run.take() {
                rows.push(LiveCell::new(group));
            }
            rows.push(entry.clone());
            continue;
        };
        for member in &source.calls {
            let cell = ToolCallCell {
                calls: vec![member.clone()],
                turn: source.turn.clone(),
                compact,
            };
            let group = cell.group();
            if let Some((kind, prev)) = &mut run {
                if Some(*kind) == group
                    && match (&prev.turn, &cell.turn) {
                        (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                        (None, None) => true,
                        _ => false,
                    }
                {
                    prev.join(cell);
                    continue;
                }
            }
            if let Some((_, prev)) = run.take() {
                rows.push(LiveCell::new(prev));
            }
            if let Some(kind) = group {
                run = Some((kind, cell));
            } else {
                rows.push(Arc::new(cell));
            }
        }
    }
    if let Some((_, group)) = run {
        rows.push(LiveCell::new(group));
    }
    rows
}

impl ToolCallCell {
    pub(crate) fn with_group_hint(
        self,
        group: Option<hanafubuki_agent_contracts::extensions::ToolGroupHint>,
    ) -> Self {
        if let Some(call) = self.calls.first() {
            call.write().group = group;
        }
        self
    }

    pub(crate) fn with_grouping(mut self, compact: bool) -> Self {
        self.compact = compact;
        self
    }

    pub(crate) fn group(&self) -> Option<ToolGroup> {
        let call = self.calls.first()?.read();
        if call.by_user {
            None
        } else if self.compact {
            ToolGroup::for_hint(&call.name, call.group)
        } else {
            ToolGroup::for_name(&call.name)
        }
    }

    /// The calls of `other` after this entry's.
    pub(crate) fn join(&mut self, other: ToolCallCell) {
        self.calls.extend(other.calls);
    }
}
