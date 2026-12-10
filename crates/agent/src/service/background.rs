//! A session's background work, for its host: what it holds open, the
//! events it has not read, whether it is woken for them, a root's tree in
//! full, and the woken turn a host submits when it is told
//! `AgentBackgroundEvent::Woken`.

use std::sync::Arc;

use hanafubuki_agent_foundation::blocking::run_blocking_operation;
use hanafubuki_agent_kernel::{
    AgentError, AgentEventSink, AgentSessionId, AgentWakePolicy, AgentWakeTurnAccepted,
};

use super::AgentApplicationService;
use crate::wake::{AgentBackgroundStatus, AgentBackgroundTasks};

impl AgentApplicationService {
    /// Work a server must drain before releasing its runtime.
    pub fn has_active_work(&self) -> bool {
        self.wakes.runs.has_live_runs()
            || self.inputs.active()
            || self.core.has_active_work()
            || (self.driver.wakes_on_background_tasks()
                && self
                    .core
                    .sessions_with_pending_wakes()
                    .into_iter()
                    .any(|session| {
                        crate::wake::root_of(&self.driver, session)
                            .is_ok_and(|root| self.wakes.pauses.pause(root).is_none())
                    }))
    }

    /// Resumes the background work of a paused root, including descendants
    /// whose queued updates have not yet produced an update for the root.
    /// A host's submission of one wake turn does not clear this pause.
    pub fn resume_background_wakes(&self, root: AgentSessionId) -> Result<(), AgentError> {
        if self.driver.snapshot(root)?.parent_session_id.is_some() {
            return Err(AgentError::InvalidInput(
                "resume background work from its main conversation".to_string(),
            ));
        }
        self.wakes.pauses.person_message(root);
        self.wakes.signals.signal(root);
        self.wakes.feed.hint(root);
        Ok(())
    }

    /// Starts the turn that delivers `session_id`'s queued wake events (what
    /// its sub-agents reported): a `Programmatic` turn whose only opener is
    /// the events, in the session's permission mode, with no user message.
    /// Returns it with the events it delivers. `Ok(None)` when nothing is
    /// queued any more, when a turn runs (it delivers them at its next
    /// step), or when the session is not woken (`wakeOnBackgroundTasks` is
    /// off, or it is a side conversation or a review). It runs while the
    /// session's wakes are paused too: the host asked for it. Each one
    /// counts toward the runaway bound.
    pub async fn submit_wake_turn_with_sink(
        &self,
        session_id: AgentSessionId,
        event_sink: Arc<dyn AgentEventSink>,
    ) -> Result<Option<AgentWakeTurnAccepted>, String> {
        if self.wakes.is_deferred(session_id) {
            return Ok(None);
        }
        let session = self.activate_provider_session(session_id).await?;
        if session.wake_policy == AgentWakePolicy::Off
            || session.mode == crate::AgentSessionMode::Plan
        {
            return Ok(None);
        }
        let input = self
            .driver
            .prepare_turn(session_id, None, None)
            .await
            .map_err(|error| error.to_string())?;
        let core = self.core.clone();
        let accepted = hanafubuki_agent_foundation::blocking::run_blocking_operation(
            self.blocking.as_ref(),
            "agent wake turn admission worker",
            move || {
                core.submit_wake_turn_with_sink(session_id, input, event_sink)
                    .map_err(|error| error.to_string())
            },
        )
        .await??;
        if accepted.is_some() {
            self.wakes.pauses.woken(session_id);
            self.wakes.feed.hint(session_id);
        }
        Ok(accepted)
    }

    /// What `session_id`'s background work holds open, the events it has
    /// not read, and whether it is woken for them. Its agents are those
    /// this instance runs for it, read before its queue: an agent counts
    /// until its end is queued, so one that ended is counted or queued,
    /// never neither. Cheap; it may load the session.
    pub fn background_status(
        &self,
        session_id: AgentSessionId,
    ) -> Result<AgentBackgroundStatus, AgentError> {
        self.wakes.status(&self.driver, session_id)
    }

    /// The background work of `root`'s tree in full: its sub-agents (each
    /// as `subagents` lists it, with its last answer's start), its
    /// background terminals with their recent output, the events queued on it
    /// and whether it is woken for them. The counts agree with
    /// [`Self::background_status`]: an agent listed as running is one it
    /// counts. Read it again when told `AgentBackgroundEvent::Changed`. It
    /// lists the tree's sessions and reads their last answers off the
    /// async runtime.
    pub async fn background_tasks(
        &self,
        root: AgentSessionId,
    ) -> Result<AgentBackgroundTasks, AgentError> {
        let (driver, wakes) = (self.driver.clone(), self.wakes.clone());
        run_blocking_operation(
            self.blocking.as_ref(),
            "agent background tasks worker",
            move || wakes.tasks(&driver, root, true),
        )
        .await
        .map_err(AgentError::Internal)?
    }
}
