//! Inputs accepted by a serving runtime stay with that runtime through disconnects.
use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;

use hanafubuki_agent_kernel::{AgentEventSink, AgentSessionId, AgentTurnAccepted};
use parking_lot::Mutex;
use tokio::sync::watch;

use super::AgentApplicationService;
use crate::AgentTurnRequest;
pub use hanafubuki_agent_client_types::{AgentInputReceipt, AgentInputState};

pub enum AgentSubmittedInput {
    Message(AgentTurnRequest),
    Shell(String),
}

pub struct AgentInputTicket {
    pub id: String,
    pub changes: watch::Receiver<AgentInputState>,
}

struct Entry {
    input: Option<(AgentSubmittedInput, Arc<dyn AgentEventSink>)>,
    when_idle: bool,
    state: watch::Sender<AgentInputState>,
}

#[derive(Default)]
struct SessionInputs {
    entries: BTreeMap<String, Entry>,
    pending: VecDeque<String>,
    processing: bool,
}

#[derive(Default)]
pub(super) struct InputQueues(Mutex<BTreeMap<AgentSessionId, SessionInputs>>);

impl InputQueues {
    pub(super) fn active(&self) -> bool {
        self.0.lock().values().any(|queue| queue.processing)
    }
    pub(super) fn forget_session(&self, session: AgentSessionId) {
        if let Some(queue) = self.0.lock().remove(&session) {
            for entry in queue
                .entries
                .into_values()
                .filter(|entry| entry.input.is_some())
            {
                entry.state.send_replace(AgentInputState::Cancelled);
            }
        }
    }
}

impl AgentApplicationService {
    /// An operation id identifies one input within the session. A retry observes the same admission.
    pub fn accept_input(
        &self,
        session: AgentSessionId,
        id: String,
        input: AgentSubmittedInput,
        when_idle: bool,
        sink: Arc<dyn AgentEventSink>,
    ) -> Result<AgentInputTicket, String> {
        if id.is_empty() {
            return Err("an input needs an operation id".into());
        }
        self.snapshot(session).map_err(|e| e.to_string())?;
        let mut queues = self.inputs.0.lock();
        let queue = queues.entry(session).or_default();
        if let Some(entry) = queue.entries.get(&id) {
            return Ok(AgentInputTicket {
                id,
                changes: entry.state.subscribe(),
            });
        }
        let runtime = tokio::runtime::Handle::try_current()
            .map_err(|_| "input submission requires an async runtime")?;
        let (state, changes) = watch::channel(AgentInputState::Queued);
        queue.entries.insert(
            id.clone(),
            Entry {
                input: Some((input, sink)),
                when_idle,
                state,
            },
        );
        queue.pending.push_back(id.clone());
        if !queue.processing {
            queue.processing = true;
            let service = self.clone();
            runtime.spawn(async move { service.process_inputs(session).await });
        }
        Ok(AgentInputTicket { id, changes })
    }

    pub fn input_receipts(&self, session: AgentSessionId) -> Vec<AgentInputReceipt> {
        let queues = self.inputs.0.lock();
        queues
            .get(&session)
            .into_iter()
            .flat_map(|queue| &queue.entries)
            .map(|(id, entry)| AgentInputReceipt {
                id: id.clone(),
                state: entry.state.borrow().clone(),
            })
            .collect()
    }

    /// Remove an unstarted input or acknowledge a delivered receipt.
    pub fn release_input(&self, session: AgentSessionId, id: &str) -> Result<(), String> {
        let mut queues = self.inputs.0.lock();
        let Some(queue) = queues.get_mut(&session) else {
            return Ok(());
        };
        if let Some(entry) = queue.entries.get(id) {
            if matches!(*entry.state.borrow(), AgentInputState::Submitting) {
                return Err("the input is being admitted".into());
            }
            if entry.input.is_some() {
                entry.state.send_replace(AgentInputState::Cancelled);
            }
        }
        queue.entries.remove(id);
        queue.pending.retain(|key| key != id);
        if !queue.processing && queue.entries.is_empty() {
            queues.remove(&session);
        }
        Ok(())
    }

    async fn process_inputs(&self, session: AgentSessionId) {
        loop {
            let (id, when_idle, state) = {
                let mut queues = self.inputs.0.lock();
                let Some(queue) = queues.get_mut(&session) else {
                    return;
                };
                let Some(id) = queue.pending.pop_front() else {
                    queue.processing = false;
                    if queue.entries.is_empty() {
                        queues.remove(&session);
                    }
                    return;
                };
                let entry = &queue.entries[&id];
                (id, entry.when_idle, entry.state.clone())
            };
            if when_idle {
                let mut cancelled = state.subscribe();
                tokio::select! {
                    result = self.wait_for_input(session) => {
                        if let Err(error) = result {
                            if let Some(entry) = self.inputs.0.lock().get_mut(&session).and_then(|q| q.entries.get_mut(&id)) {
                                entry.input.take();
                                state.send_replace(AgentInputState::Failed { message: error });
                            }
                            continue;
                        }
                    }
                    _ = cancelled.wait_for(|s| matches!(s, AgentInputState::Cancelled)) => continue,
                }
            }
            let Some((input, sink)) = self
                .inputs
                .0
                .lock()
                .get_mut(&session)
                .and_then(|queue| queue.entries.get_mut(&id))
                .and_then(|entry| {
                    entry.state.send_replace(AgentInputState::Submitting);
                    entry.input.take()
                })
            else {
                continue;
            };
            let result: Result<AgentTurnAccepted, String> = match input {
                AgentSubmittedInput::Message(input) => {
                    self.submit_turn_with_sink(session, input, sink).await
                }
                AgentSubmittedInput::Shell(command) => {
                    self.submit_user_shell_command_with_sink(session, command, sink)
                        .await
                }
            };
            state.send_replace(match result {
                Ok(turn) => AgentInputState::Started { turn },
                Err(message) => AgentInputState::Failed { message },
            });
        }
    }

    async fn wait_for_input(&self, session: AgentSessionId) -> Result<(), String> {
        self.wakes.wait_for_deferral(session).await;
        self.core
            .wait_for_idle_session(session)
            .await
            .map_err(|e| e.to_string())
    }
}
