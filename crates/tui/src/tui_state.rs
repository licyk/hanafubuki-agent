//! A view of server-owned display state. Writes are ordered and carry only changed marks.
use crate::agent_bridge::backend::AgentBackend;
use crate::app::WorkspaceEvent;
use crate::app_event::{AppEvent, AppEventSender};
pub(crate) use hanafubuki_agent_client_types::AgentsMarks;
use hanafubuki_agent_client_types::{AgentInterfacePatch, AgentInterfaceState};
use hanafubuki_agent_session_types::AgentSessionId;
use std::collections::BTreeSet;
use std::sync::{mpsc, Arc};
use tokio::sync::mpsc as queue;
use uuid::Uuid;
type Completion = mpsc::SyncSender<Result<(), String>>;

pub(crate) struct TuiState {
    pub(crate) agents: AgentsMarks,
    sent: AgentsMarks,
    pub(crate) id: Uuid,
    pub(crate) ready: bool,
    pub(crate) mention_usage: Vec<String>,
    sender: queue::UnboundedSender<(AgentInterfacePatch, Option<Completion>)>,
    events: AppEventSender,
}

impl TuiState {
    pub(crate) fn start(
        backend: Arc<dyn AgentBackend>,
        io: &hanafubuki_agent_runtime::ContainedRuntime,
        events: AppEventSender,
    ) -> Self {
        let id = Uuid::new_v4();
        let (sender, mut rx) =
            queue::unbounded_channel::<(AgentInterfacePatch, Option<Completion>)>();
        let notify = events.clone();
        io.handle().spawn(async move {
            hanafubuki_agent_foundation::startup_timings::mark("interface_state");
            let state =
                backend
                    .interface_state()
                    .await
                    .unwrap_or_else(|error| AgentInterfaceState {
                        warning: Some(error),
                        ..Default::default()
                    });
            hanafubuki_agent_foundation::startup_timings::mark("interface_state_ready");
            notify.send(AppEvent::Workspace(WorkspaceEvent::TuiStateLoaded(
                id,
                Box::new(state),
            )));

            while let Some((patch, completion)) = rx.recv().await {
                let changed = !(patch.pinned.is_empty()
                    && patch.hidden.is_empty()
                    && patch.seen.is_empty()
                    && patch.mention.is_none());
                let result = if changed {
                    backend.patch_interface_state(patch).await
                } else {
                    Ok(())
                };
                if let Err(reason) = &result {
                    notify.send(AppEvent::Workspace(WorkspaceEvent::TuiStateNotSaved(
                        id,
                        reason.clone(),
                    )));
                }
                if let Some(done) = completion {
                    let _ = done.send(result);
                }
            }
        });
        Self {
            id,
            ready: false,
            agents: Default::default(),
            sent: Default::default(),
            mention_usage: Vec::new(),
            sender,
            events,
        }
    }

    pub(crate) fn install(&mut self, state: AgentInterfaceState) {
        self.sent = state.agents.clone();
        let seen = std::mem::take(&mut self.agents.seen);
        self.agents = state.agents;
        self.agents.seen.extend(seen);
        let mentions = std::mem::replace(&mut self.mention_usage, state.mention_usage);
        self.ready = true;
        for identity in mentions {
            self.record_mention(identity);
        }
        self.save();
    }

    pub(crate) fn record_mention(&mut self, identity: String) {
        self.mention_usage.push(identity.clone());
        self.mention_usage
            .drain(..self.mention_usage.len().saturating_sub(50));
        self.queue(Some(identity), None)
    }
    pub(crate) fn save(&mut self) {
        self.queue(None, None)
    }
    pub(crate) fn save_now(&mut self) -> Result<(), String> {
        if !self.ready {
            return Ok(());
        }
        let (done, result) = mpsc::sync_channel(1);
        self.queue(None, Some(done));
        result
            .recv()
            .map_err(|_| "interface state connection closed".to_string())?
    }
    fn queue(&mut self, mention: Option<String>, done: Option<Completion>) {
        if !self.ready || (done.is_none() && mention.is_none() && self.sent == self.agents) {
            return;
        }
        let old = &self.sent;
        let now = &self.agents;
        let seen = old
            .seen
            .keys()
            .chain(now.seen.keys())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .filter(|id| old.seen.get(id) != now.seen.get(id))
            .map(|id| (*id, now.seen.get(id).copied()))
            .collect();
        let patch = AgentInterfacePatch {
            pinned: changed_set(&old.pinned, &now.pinned),
            hidden: changed_set(&old.hidden, &now.hidden),
            seen,
            mention,
        };
        if self.sender.send((patch, done)).is_ok() {
            self.sent = now.clone()
        } else {
            self.events
                .send(AppEvent::Workspace(WorkspaceEvent::TuiStateNotSaved(
                    self.id,
                    "interface state connection closed".into(),
                )));
        }
    }
}
fn changed_set(
    old: &BTreeSet<AgentSessionId>,
    new: &BTreeSet<AgentSessionId>,
) -> Vec<(AgentSessionId, bool)> {
    old.symmetric_difference(new)
        .map(|id| (*id, new.contains(id)))
        .collect()
}
