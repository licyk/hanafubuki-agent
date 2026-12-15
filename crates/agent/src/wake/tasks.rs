//! What a session's background work holds open, as its host reads it: the
//! counts ([`AgentBackgroundStatus`]) and a root's tree in full
//! ([`AgentBackgroundTasks`]). Both read the runs this instance keeps
//! before the session's queue: an agent counts as running from before
//! `spawn_agent` returns until its end is queued, so one that ended is
//! running or queued in what either answers, never neither.

use hanafubuki_agent_kernel::{AgentBackgroundWork, AgentError, AgentSessionId, AgentWakePolicy};

use super::{AgentWakeState, Wakes};
use crate::session_driver::AgentSessionDriver;

pub use hanafubuki_agent_client_types::{
    AgentBackgroundStatus, AgentBackgroundTasks, AgentBackgroundTerminal,
};

impl Wakes {
    fn task_work(
        &self,
        driver: &AgentSessionDriver,
        root: AgentSessionId,
    ) -> Result<(AgentBackgroundWork, Vec<AgentSessionId>), AgentError> {
        let agents = self.runs.live_agents(driver, root)?.len();
        let mut terminals = driver.background_work(root).terminals;
        let sides = driver
            .side_terminal_counts(root)
            .into_iter()
            .map(|(owner, count)| {
                terminals += count;
                owner
            })
            .collect();
        Ok((AgentBackgroundWork { agents, terminals }, sides))
    }

    /// `session_id`'s counts. Blocks.
    pub(crate) fn status(
        &self,
        driver: &AgentSessionDriver,
        session_id: AgentSessionId,
    ) -> Result<AgentBackgroundStatus, AgentError> {
        let (work, _) = self.task_work(driver, session_id)?;
        let (pending_wake_events, wake) = self.queue(driver, session_id)?;
        Ok(AgentBackgroundStatus {
            work,
            pending_wake_events,
            wake,
        })
    }

    /// `root`'s tree, its agents with their last answers when `answers`
    /// says so. Blocks.
    pub(crate) fn tasks(
        &self,
        driver: &AgentSessionDriver,
        root: AgentSessionId,
        answers: bool,
    ) -> Result<AgentBackgroundTasks, AgentError> {
        let agents = self.runs.tree_statuses(driver, root, answers)?;
        let (work, sides) = self.task_work(driver, root)?;
        let mut terminals = Vec::new();
        for owner in std::iter::once(root)
            .chain(sides)
            .chain(agents.iter().map(|agent| agent.session_id))
        {
            let rows = driver.background_terminals(owner)?;
            if rows.is_empty() {
                continue;
            }
            // A temporary chat may already have closed since the session list.
            let owner_title = match driver.loaded_snapshot(owner) {
                Ok(session) => session.title.map(|title| title.value),
                Err(AgentError::SessionNotFound) => continue,
                Err(error) => return Err(error),
            };
            for mut terminal in rows {
                if !answers {
                    terminal.recent_output.clear();
                    terminal.updated_at_ms = 0;
                }
                terminals.push(AgentBackgroundTerminal {
                    owner,
                    owner_title: owner_title.clone(),
                    terminal,
                });
            }
        }
        let (pending_wake_events, wake) = self.queue(driver, root)?;
        Ok(AgentBackgroundTasks {
            work,
            agents,
            terminals,
            pending_wake_events,
            wake,
        })
    }

    /// What is queued on `session_id`, and whether it is woken for it.
    fn queue(
        &self,
        driver: &AgentSessionDriver,
        session_id: AgentSessionId,
    ) -> Result<(usize, AgentWakeState), AgentError> {
        let session = driver.snapshot(session_id)?;
        let wake =
            if session.wake_policy == AgentWakePolicy::Off || !driver.wakes_on_background_tasks() {
                AgentWakeState::Off
            } else {
                match self.pauses.pause(root_of(driver, session_id)?) {
                    Some(reason) => AgentWakeState::Paused { reason },
                    None => AgentWakeState::On,
                }
            };
        Ok((session.pending_wake_events, wake))
    }
}

/// The session at the top of `session_id`'s lineage: the session itself
/// when it has no parent. Blocks.
pub(crate) fn root_of(
    driver: &AgentSessionDriver,
    session_id: AgentSessionId,
) -> Result<AgentSessionId, AgentError> {
    let mut session = session_id;
    while let Some(parent) = driver.snapshot(session)?.parent_session_id {
        session = parent;
    }
    Ok(session)
}
