//! Non-owning thread inspection. Only the destination's activation path
//! may acquire the writer, load model state, or recover interrupted work.

use super::*;
use crate::AgentThreadReceipt;

pub struct AgentThreadOperation<'a> {
    pub node_id: Option<&'a str>,
    pub thread_id: AgentSessionId,
    pub operation_id: &'a str,
}

pub struct AgentThreadObservation {
    pub summary: AgentSessionSummary,
    pub turn_id: Option<AgentTurnId>,
    pub last_wake_sequence: u64,
    pub receipt: Option<AgentThreadReceipt>,
    pub waiting_for_approval: bool,
    pub other_writer: bool,
    pub loaded: bool,
}

impl AgentService {
    pub fn subscribe_session_changes(
        &self,
        id: AgentSessionId,
    ) -> tokio::sync::watch::Receiver<u64> {
        self.inner.sessions.subscribe(id)
    }

    /// Off the async runtime. A matching receipt never returns the body.
    pub fn observe_thread(
        &self,
        id: AgentSessionId,
        operation: Option<AgentThreadOperation<'_>>,
    ) -> Result<AgentThreadObservation, AgentError> {
        let receipt = |queue: &crate::AgentWakeQueue| {
            operation.as_ref().and_then(|op| {
                queue
                    .thread_receipt(op.node_id, op.thread_id, op.operation_id)
                    .cloned()
            })
        };
        let mut observation = if let Some(cell) = self.inner.sessions.find(id) {
            let record = cell.lock_after_persistence_blocking()?;
            if record.lineage.ephemeral || record.status.disposing {
                return Err(AgentError::SessionNotFound);
            }
            AgentThreadObservation {
                summary: session_summary(id, &record),
                turn_id: record.runtime.turn.as_ref().map(|turn| turn.id),
                last_wake_sequence: record.runtime.wake_queue.last_sequence,
                receipt: receipt(&record.runtime.wake_queue),
                waiting_for_approval: false,
                other_writer: false,
                loaded: true,
            }
        } else {
            let (runtime, other_writer) = self
                .inner
                .history_store
                .observe_runtime(id)
                .map_err(history_store_error)?;
            AgentThreadObservation {
                summary: runtime.summary(),
                turn_id: runtime.turn.as_ref().map(|turn| turn.id),
                last_wake_sequence: runtime.wake_queue.last_sequence,
                receipt: receipt(&runtime.wake_queue),
                waiting_for_approval: false,
                other_writer,
                loaded: false,
            }
        };
        if observation.summary.parent_session_id.is_some() || observation.summary.origin.is_some() {
            return Err(AgentError::SessionNotFound);
        }
        if observation.loaded {
            observation.waiting_for_approval =
                self.inner.pending_approvals.lock().values().any(|route| {
                    route.identity.session_id == id
                        && Some(route.identity.turn_id) == observation.turn_id
                });
        }
        Ok(observation)
    }
}
