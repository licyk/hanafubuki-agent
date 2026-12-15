//! What a session's background work holds open: its sub-agents still
//! working, two levels deep, and their background terminals still
//! running (`terminal.rs`). Only loaded sessions are read: one that runs
//! a turn is loaded, and one that is not runs nothing.

use super::*;
use crate::{AgentBackgroundWork, AgentSessionOrigin};

/// How many levels of sub-agents below a session are counted.
const COUNTED_LEVELS: usize = 2;

impl AgentService {
    /// Live work across every loaded session, including ephemeral children.
    pub fn has_active_work(&self) -> bool {
        if !self.inner.managed_turns.lock().is_empty()
            || !self.inner.managed_background.lock().is_empty()
        {
            return true;
        }
        self.inner.sessions.cells().iter().any(|cell| {
            cell.lock().is_ok_and(|record| {
                has_active_operation(&record) || record.runtime.background_terminals.running() != 0
            })
        })
    }

    pub fn sessions_with_pending_wakes(&self) -> Vec<AgentSessionId> {
        self.inner
            .sessions
            .cells()
            .into_iter()
            .filter(|cell| {
                cell.lock().is_ok_and(|record| {
                    record.settings.config.mode != crate::AgentSessionMode::Plan
                        && wake_events_pending(&record)
                })
            })
            .map(|cell| cell.session_id())
            .collect()
    }

    /// Side chats are visible to the task manager, but do not keep the
    /// parent awake. An unloaded saved chat cannot own a running process.
    pub fn side_terminal_counts(&self, parent: AgentSessionId) -> Vec<(AgentSessionId, usize)> {
        let mut sides = self
            .inner
            .sessions
            .cells()
            .into_iter()
            .filter_map(|cell| {
                let record = cell.lock().ok()?;
                (record.lineage.parent_session_id == Some(parent)
                    && record.lineage.origin == Some(AgentSessionOrigin::Side))
                .then(|| {
                    (
                        cell.session_id(),
                        record.runtime.background_terminals.running(),
                    )
                })
            })
            .collect::<Vec<_>>();
        sides.sort_unstable_by_key(|(id, _)| *id);
        sides
    }

    /// The session's background work now. Each session is locked in turn,
    /// never two at once.
    pub fn background_work(&self, session_id: AgentSessionId) -> AgentBackgroundWork {
        self.tree_work(session_id, COUNTED_LEVELS)
    }

    /// The background work the session is woken for: none while its wake
    /// policy is off.
    pub(in crate::service) fn background_work_waking(
        &self,
        session_id: AgentSessionId,
    ) -> Result<AgentBackgroundWork, AgentError> {
        let policy = self.session(session_id)?.lock()?.runtime.wake_policy;
        Ok(match policy {
            AgentWakePolicy::On => self.background_work(session_id),
            AgentWakePolicy::Off => AgentBackgroundWork::default(),
        })
    }

    fn tree_work(&self, session_id: AgentSessionId, levels: usize) -> AgentBackgroundWork {
        let mut work = AgentBackgroundWork {
            agents: 0,
            terminals: self.background_terminals(session_id),
        };
        if levels == 0 {
            return work;
        }
        for cell in self.inner.sessions.cells() {
            let (child, running) = match cell.lock() {
                Ok(record) => (
                    record.lineage.parent_session_id == Some(session_id)
                        && record.lineage.origin == Some(AgentSessionOrigin::Subagent),
                    record
                        .runtime
                        .turn
                        .as_ref()
                        .is_some_and(|turn| !turn.phase.is_terminal()),
                ),
                Err(_) => (false, false),
            };
            if !child {
                continue;
            }
            let descendants = self.tree_work(cell.session_id(), levels - 1);
            work.agents += usize::from(running || !descendants.is_empty()) + descendants.agents;
            work.terminals += descendants.terminals;
        }
        work
    }
}
