//! Inputs accepted by a serving runtime stay with that runtime through disconnects.
use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;

use hanafubuki_agent_client_types::AgentInputDraft;
use hanafubuki_agent_kernel::{
    AgentEvent, AgentEventKind, AgentEventSink, AgentSessionId, AgentTurnAccepted,
};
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
    pub draft: Option<AgentInputDraft>,
}

type Observer = Arc<dyn Fn(AgentInputReceipt) + Send + Sync>;

struct Admission {
    id: String,
    draft: Option<AgentInputDraft>,
    state: watch::Sender<AgentInputState>,
    observe: Observer,
}

impl Admission {
    fn finish(&self, state: AgentInputState) {
        if self.state.send_if_modified(|old| {
            if matches!(old, AgentInputState::Queued | AgentInputState::Submitting) {
                *old = state.clone();
                true
            } else {
                false
            }
        }) && self.draft.is_some()
        {
            (self.observe)(AgentInputReceipt {
                id: self.id.clone(),
                draft: self.draft.clone(),
                state,
            });
        }
    }
}

struct AdmissionSink {
    admission: Arc<Admission>,
    inner: Arc<dyn AgentEventSink>,
}

impl AgentEventSink for AdmissionSink {
    fn emit(&self, event: AgentEvent) {
        if let (AgentEventKind::TurnStarted { .. }, Some(turn_id)) = (&event.kind, event.turn_id) {
            self.admission.finish(AgentInputState::Started {
                turn: AgentTurnAccepted {
                    session_id: event.session_id,
                    turn_id,
                    generation: event.generation,
                },
            });
        }
        self.inner.emit(event);
    }
}

struct Entry {
    sequence: u64,
    admission: Arc<Admission>,
    input: Option<(AgentSubmittedInput, Arc<dyn AgentEventSink>)>,
    blocking_turn: Option<hanafubuki_agent_kernel::AgentTurnId>,
}

#[derive(Default)]
struct SessionInputs {
    entries: BTreeMap<String, Entry>,
    pending: VecDeque<String>,
    processing: bool,
    sequence: u64,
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
                entry
                    .admission
                    .state
                    .send_replace(AgentInputState::Cancelled);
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
        observe: Observer,
    ) -> Result<AgentInputTicket, String> {
        if id.is_empty() {
            return Err("an input needs an operation id".into());
        }
        let snapshot = self.snapshot(session).map_err(|e| e.to_string())?;
        let mut queues = self.inputs.0.lock();
        let queue = queues.entry(session).or_default();
        if let Some(entry) = queue.entries.get(&id) {
            return Ok(AgentInputTicket {
                id,
                changes: entry.admission.state.subscribe(),
                draft: entry.admission.draft.clone(),
            });
        }
        let runtime = tokio::runtime::Handle::try_current()
            .map_err(|_| "input submission requires an async runtime")?;
        let (state, changes) = watch::channel(AgentInputState::Queued);
        let draft = when_idle.then(|| match &input {
            AgentSubmittedInput::Message(input) => AgentInputDraft {
                text: input.text.clone(),
                shell: false,
                images: input.images.clone(),
            },
            AgentSubmittedInput::Shell(command) => AgentInputDraft {
                text: format!("!{command}"),
                shell: true,
                images: Vec::new(),
            },
        });
        queue.sequence += 1;
        let admission = Arc::new(Admission {
            id: id.clone(),
            draft: draft.clone(),
            state: state.clone(),
            observe,
        });
        queue.entries.insert(
            id.clone(),
            Entry {
                sequence: queue.sequence,
                admission: admission.clone(),
                input: Some((
                    input,
                    Arc::new(AdmissionSink {
                        inner: sink,
                        admission,
                    }),
                )),
                blocking_turn: snapshot
                    .turn
                    .filter(|turn| !turn.phase.is_terminal())
                    .map(|turn| turn.id),
            },
        );
        queue.pending.push_back(id.clone());
        if !queue.processing {
            queue.processing = true;
            let service = self.clone();
            runtime.spawn(async move { service.process_inputs(session).await });
        }
        Ok(AgentInputTicket { id, changes, draft })
    }

    pub fn input_receipts(&self, session: AgentSessionId) -> Vec<AgentInputReceipt> {
        let queues = self.inputs.0.lock();
        let mut entries: Vec<_> = queues
            .get(&session)
            .into_iter()
            .flat_map(|queue| &queue.entries)
            .collect();
        entries.sort_unstable_by_key(|(_, entry)| entry.sequence);
        entries
            .into_iter()
            .map(|(id, entry)| AgentInputReceipt {
                id: id.clone(),
                state: entry.admission.state.borrow().clone(),
                draft: entry.admission.draft.clone(),
            })
            .collect()
    }

    /// Remove an unstarted input or acknowledge a delivered receipt.
    pub fn release_input(
        &self,
        session: AgentSessionId,
        id: &str,
        queued_only: bool,
    ) -> Result<(), String> {
        let mut queues = self.inputs.0.lock();
        let Some(queue) = queues.get_mut(&session) else {
            return if queued_only {
                Err("this input is no longer queued".into())
            } else {
                Ok(())
            };
        };
        if queued_only
            && !queue
                .entries
                .get(id)
                .is_some_and(|entry| entry.input.is_some())
        {
            return Err("this input is no longer queued".into());
        }
        if let Some(entry) = queue.entries.get(id) {
            if matches!(*entry.admission.state.borrow(), AgentInputState::Submitting) {
                return Err("the input is being admitted".into());
            }
            if entry.input.is_some() {
                entry
                    .admission
                    .state
                    .send_replace(AgentInputState::Cancelled);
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
            let (id, blocking_turn, admission) = {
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
                (id, entry.blocking_turn, entry.admission.clone())
            };
            if admission.draft.is_some() {
                let mut cancelled = admission.state.subscribe();
                tokio::select! {
                    result = self.wait_for_input(session) => match result {
                        Ok(Some(interrupted)) if Some(interrupted) == blocking_turn => {
                            self.return_queued_inputs(session);
                            continue;
                        }
                        Err(message) => {
                            if let Some(entry) = self.inputs.0.lock().get_mut(&session).and_then(|q| q.entries.get_mut(&id)) {
                                entry.input.take();
                            }
                            admission.finish(AgentInputState::Failed { message });
                            continue;
                        }
                        Ok(_) => {}
                    },
                    _ = cancelled.wait_for(|s| matches!(s, AgentInputState::Cancelled | AgentInputState::Returned)) => continue,
                }
            }
            let Some((input, sink)) = self
                .inputs
                .0
                .lock()
                .get_mut(&session)
                .and_then(|queue| queue.entries.get_mut(&id))
                .and_then(|entry| {
                    let input = entry.input.take()?;
                    entry
                        .admission
                        .state
                        .send_replace(AgentInputState::Submitting);
                    Some(input)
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
            admission.finish(match result {
                Ok(turn) => AgentInputState::Started { turn },
                Err(message) => AgentInputState::Failed { message },
            });
        }
    }

    pub(super) fn return_queued_inputs(&self, session: AgentSessionId) {
        let mut returned = vec![];
        if let Some(queue) = self.inputs.0.lock().get_mut(&session) {
            for entry in queue.entries.values_mut() {
                if entry.admission.draft.is_some() && entry.input.take().is_some() {
                    returned.push((entry.sequence, entry.admission.clone()));
                }
            }
        }
        returned.sort_unstable_by_key(|(sequence, _)| std::cmp::Reverse(*sequence));
        for (_, admission) in returned {
            admission.finish(AgentInputState::Returned);
        }
    }

    async fn wait_for_input(
        &self,
        session: AgentSessionId,
    ) -> Result<Option<hanafubuki_agent_kernel::AgentTurnId>, String> {
        self.wakes.wait_for_deferral(session).await;
        self.core
            .wait_for_idle_session(session)
            .await
            .map_err(|e| e.to_string())
    }
}
