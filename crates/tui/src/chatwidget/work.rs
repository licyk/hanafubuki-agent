//! Update each background activity in place, including its terminal event.
//!
//! A compaction runs with no turn (`/compact`), so while one is in flight
//! the chat counts as busy: Tab queues what was typed instead of sending it
//! into a session that cannot take a turn yet, and the queue moves once the
//! compaction ends.

use super::ChatWidget;
use crate::agent_bridge::{Warning, WarningSource, WorkSnapshot};
use crate::history_cell::{LiveCell, PlainHistoryCell, TurnTools, WorkCell};

impl ChatWidget {
    pub(super) fn work_turn(&mut self) -> Option<std::sync::Arc<TurnTools>> {
        self.bottom_pane
            .is_task_running()
            .then(|| self.turn_details().entry())
    }

    pub(crate) fn add_turn_note(&mut self, mut cell: PlainHistoryCell) {
        cell.group_with_work(|| self.work_turn());
        self.add_to_history(cell);
    }

    pub(super) fn on_work(&mut self, work: WorkSnapshot) {
        let completed = work.completed_at.is_some();
        if work.is_compaction() && !self.bottom_pane.is_task_running() {
            self.set_compacting(!completed);
        }
        let cell = match self.work_entries.get(&work.id) {
            Some(cell) if cell.cell().finished() => return,
            Some(cell) => {
                let cell = cell.clone();
                cell.update(|cell| cell.update(work.clone()));
                cell
            }
            None => {
                let mut entry = WorkCell::new(work.clone());
                entry.turn = self.work_turn();
                let cell = LiveCell::new(entry);
                self.insert_live_entry(cell.clone());
                self.work_entries.insert(work.id, cell.clone());
                cell
            }
        };
        if let Some(warning) = work.warning {
            self.warnings
                .push(Warning::new(WarningSource::Compaction, warning));
        }
        if completed {
            self.complete_live_entry(cell);
        }
        self.request_redraw();
    }
}
