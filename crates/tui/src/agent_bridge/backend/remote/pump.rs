//! The peer's events into the interface's loop: each arrives with the peer's
//! session id and is handed on with this interface's, so every comparison the
//! widget makes holds. A dropped connection says so here too — the peer's
//! turns keep running, and reconnecting takes them back over.

use crate::agent_bridge::AgentReply;
use crate::app_event::AppEvent;
use std::{collections::BTreeMap, sync::Arc};

use hanafubuki_agent_app_server_client::RemoteEvent;
use hanafubuki_agent_session_types::{AgentEvent, AgentEventBatch};

use super::Remote;

use tokio::sync::mpsc::{unbounded_channel, UnboundedSender};
use uuid::Uuid;

// Session events can precede the resume response. Only the event pump owns
// the displayed cursor. The client's reconnect cursor also includes events
// in the answer that the UI has not processed yet.
pub(super) enum Takeover {
    Begin(u64, Uuid),
    End(u64, Uuid, Option<ResumeBatch>),
}

pub(super) struct ResumeBatch {
    first: u64,
    next: u64,
    events: Vec<AgentEvent>,
}

#[derive(Default)]
struct Held {
    token: Uuid,
    events: BTreeMap<u64, AgentEvent>,
    lagged: bool,
}

pub(in crate::agent_bridge::backend) struct Opening<'a> {
    tx: Option<&'a UnboundedSender<Takeover>>,
    peer: u64,
    token: Uuid,
}

impl Remote {
    pub(in crate::agent_bridge::backend) fn opening(&self, peer: u64) -> Opening<'_> {
        let token = Uuid::new_v4();
        let tx = self.takeovers.get();
        if let Some(tx) = tx {
            let _ = tx.send(Takeover::Begin(peer, token));
        }
        Opening { tx, peer, token }
    }
}

impl Opening<'_> {
    pub(in crate::agent_bridge::backend) fn resume(
        mut self,
        first: u64,
        mut answer: serde_json::Value,
    ) {
        let Some(tx) = self.tx.take() else { return };
        let next = answer
            .get("nextSequence")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(first);
        let mut events = Vec::new();
        if next > first {
            if let Some(rows) = answer
                .get_mut("events")
                .and_then(serde_json::Value::as_array_mut)
            {
                for row in rows {
                    if row
                        .get("sequence")
                        .and_then(serde_json::Value::as_u64)
                        .is_some_and(|s| s >= first)
                    {
                        if let Ok(event) = serde_json::from_value::<AgentEvent>(row.take()) {
                            if event.session_id.value() == self.peer {
                                events.push(event);
                            }
                        }
                    }
                }
            }
        }
        let _ = tx.send(Takeover::End(
            self.peer,
            self.token,
            Some(ResumeBatch {
                first,
                next,
                events,
            }),
        ));
    }
}

impl Drop for Opening<'_> {
    fn drop(&mut self) {
        if let Some(tx) = self.tx {
            let _ = tx.send(Takeover::End(self.peer, self.token, None));
        }
    }
}

#[derive(Default)]
struct Journal {
    consumed: BTreeMap<u64, u64>,
    held: BTreeMap<u64, Held>,
}

impl Journal {
    async fn change(&mut self, remote: &Remote, command: Takeover, send: &impl Fn(AppEvent)) {
        let (peer, token, batch) = match command {
            Takeover::Begin(peer, token) => {
                self.held.entry(peer).or_default().token = token;
                return;
            }
            Takeover::End(peer, token, batch) => (peer, token, batch),
        };
        let std::collections::btree_map::Entry::Occupied(entry) = self.held.entry(peer) else {
            return;
        };
        if entry.get().token != token {
            return;
        }
        let mut held = entry.remove();
        let next = if let Some(batch) = batch {
            self.consumed.insert(peer, batch.first.saturating_sub(1));
            for event in batch.events {
                held.events.insert(event.sequence.value(), event);
            }
            Some(batch.next)
        } else {
            None
        };
        for event in held.events.into_values() {
            self.push(remote, event, send).await;
        }
        if held.lagged || next.is_some_and(|end| self.consumed[&peer].saturating_add(1) < end) {
            catch_up(remote, peer, &mut self.consumed, send).await;
        }
    }

    async fn push(&mut self, remote: &Remote, event: AgentEvent, send: &impl Fn(AppEvent)) {
        let peer = event.session_id.value();
        if let Some(pending) = self.held.get_mut(&peer) {
            pending.events.insert(event.sequence.value(), event);
            return;
        }
        // A sub-agent's session is never resumed by this interface, so the
        // peer does not hold its events for a replay (`session/events`
        // refuses it): its sparse forwarded events may skip journal
        // sequences, and there is no gap to fill.
        if remote.service.drives(peer)
            && self
                .consumed
                .get(&peer)
                .is_some_and(|last| event.sequence.value() > last.saturating_add(1))
        {
            catch_up(remote, peer, &mut self.consumed, send).await;
            if event.sequence.value() > self.consumed[&peer].saturating_add(1) {
                send(AppEvent::AgentReply(AgentReply::ReloadSession(
                    remote.local_id(peer),
                )));
                return;
            }
        }
        deliver(remote, &mut self.consumed, event, send);
    }
}

/// Puts the peer's events into the interface's own event channel, with the
/// local id of the session each belongs to.
pub(super) fn forward(
    mut events: tokio::sync::broadcast::Receiver<RemoteEvent>,
    ids: Arc<Remote>,
    sender: crate::app_event::AppEventSender,
) {
    let (tx, mut changes) = unbounded_channel();
    if ids.takeovers.set(tx).is_err() {
        return;
    }
    tokio::spawn(async move {
        let backend: Arc<dyn super::AgentBackend> = ids.clone();
        let sender = sender.untagged().for_backend(&backend);
        let send = |event| sender.send(event);
        let mut journal = Journal::default();
        loop {
            let incoming = tokio::select! {
                biased;
                Some(change) = changes.recv() => {
                    journal.change(&ids,change,&send).await;
                    continue;
                }
                incoming = events.recv()=>incoming,
            };
            let event = match incoming {
                Ok(event) => event,
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                    for peer in ids.service.driven_session_ids() {
                        if let Some(pending) = journal.held.get_mut(&peer) {
                            pending.lagged = true;
                        } else {
                            catch_up(&ids, peer, &mut journal.consumed, &send).await;
                        }
                    }
                    continue;
                }
            };
            let RemoteEvent::SessionEvent { session_id, event } = event else {
                match event {
                    RemoteEvent::InputChanged {
                        session_id,
                        receipt,
                    } => {
                        if let (Ok(peer), Ok(row)) = (
                            session_id.parse(),
                            serde_json::from_value::<
                                hanafubuki_agent_client_types::AgentInputReceipt,
                            >(receipt),
                        ) {
                            let Ok(row) = ids.local_receipt(peer, row) else {
                                continue;
                            };
                            send(AppEvent::AgentReply(AgentReply::Input(
                                crate::agent_bridge::InputReply::InputProgress(
                                    ids.local_id(peer),
                                    row,
                                ),
                            )));
                        }
                    }
                    RemoteEvent::BackgroundChanged { session_id } => {
                        if let Ok(peer) = session_id.parse() {
                            send(crate::app_event::AppEvent::AgentBackground(
                                hanafubuki_agent_client_types::AgentBackgroundEvent::Changed {
                                    root: ids.local_id(peer),
                                },
                            ));
                        }
                    }
                    RemoteEvent::TrajectoryChanged { enabled } => send(AppEvent::Trajectory(
                        Box::new(crate::plugins::trajectory::Event::Availability(enabled)),
                    )),
                    RemoteEvent::ControlLost { session_id } => {
                        if let Ok(peer) = session_id.parse() {
                            // Exclusive control moved to another connection:
                            // the subscription stays, the session goes
                            // read-only for this one.
                            send(AppEvent::AgentReply(AgentReply::SessionControl {
                                session_id: ids.local_id(peer),
                                can_write: false,
                            }));
                            send(AppEvent::Trajectory(Box::new(
                                crate::plugins::trajectory::Event::ControlLost(ids.local_id(peer)),
                            )));
                        }
                    }
                    RemoteEvent::SessionControlChanged {
                        session_id,
                        can_write,
                        ..
                    } => {
                        if let Ok(peer) = session_id.parse() {
                            send(AppEvent::AgentReply(AgentReply::SessionControl {
                                session_id: ids.local_id(peer),
                                can_write,
                            }));
                        }
                    }
                    RemoteEvent::SettingsChanged { revision } => {
                        send(AppEvent::SettingsChanged { revision })
                    }
                    RemoteEvent::InterfaceChanged { revision } => {
                        send(AppEvent::InterfaceChanged { revision })
                    }
                    RemoteEvent::ServerShutdown { reason } => {
                        journal = Journal::default();
                        send(AppEvent::AgentStatusChanged);
                        let reason =
                            reason.map_or_else(String::new, |reason| format!(" ({reason})"));
                        disconnected(&send, format!("the server is shutting down{reason}. Reconnect after it restarts to inspect the session."));
                    }
                    RemoteEvent::ExtensionsChanged => send(AppEvent::ExtensionsChanged),
                    RemoteEvent::StatusWidgetsChanged => send(AppEvent::StatusWidgetsChanged),
                    RemoteEvent::ConnectionLost { .. } => {
                        // A replacement daemon can reuse the session id but
                        // starts a fresh event journal. Resume reloads history.
                        journal = Journal::default();
                        send(AppEvent::ExtensionsOffline);
                        disconnected(&send, "Connection lost. Reconnect with /remote local or /remote <endpoint> to check the session.".into());
                    }
                    _ => {}
                }
                continue;
            };
            let Ok(peer) = session_id.parse::<u64>() else {
                continue;
            };
            let Ok(event) = serde_json::from_value::<AgentEvent>(event) else {
                continue;
            };
            if event.session_id.value() == peer {
                journal.push(&ids, event, &send).await;
            }
        }
    });
}

async fn catch_up(
    remote: &Remote,
    peer: u64,
    consumed: &mut BTreeMap<u64, u64>,
    send: &impl Fn(AppEvent),
) {
    let after = consumed.get(&peer).copied();
    let batch = remote.service.events(peer, after).await.and_then(|reply| {
        serde_json::from_value::<AgentEventBatch>(reply).map_err(|error| error.to_string())
    });
    match batch {
        Ok(batch) if batch.truncated => {
            send(AppEvent::AgentReply(AgentReply::ReloadSession(
                remote.local_id(peer),
            )));
            consumed.insert(peer, batch.next_sequence.value().saturating_sub(1));
        }
        Ok(batch) => {
            for event in batch.events {
                deliver(remote, consumed, event, send);
            }
        }
        Err(error) => send(AppEvent::AgentReply(AgentReply::Failed(error))),
    }
}

fn deliver(
    remote: &Remote,
    consumed: &mut BTreeMap<u64, u64>,
    mut event: AgentEvent,
    send: &impl Fn(AppEvent),
) {
    let peer = event.session_id.value();
    let cursor = consumed.entry(peer).or_default();
    if *cursor >= event.sequence.value() {
        return;
    }
    *cursor = event.sequence.value();
    if matches!(
        event.kind,
        hanafubuki_agent_session_types::AgentEventKind::ApprovalRequested { .. }
            | hanafubuki_agent_session_types::AgentEventKind::UserInputRequested { .. }
    ) {
        return;
    }
    event.session_id = remote.local_id(peer);
    send(AppEvent::Agent(Box::new(event)));
}

fn disconnected(send: &impl Fn(AppEvent), message: String) {
    send(AppEvent::AgentReply(AgentReply::ConnectionLost));
    send(AppEvent::AgentReply(AgentReply::Update(Box::new(
        crate::agent_bridge::TurnUpdate::Notice(message),
    ))));
}

#[cfg(test)]
mod tests;
