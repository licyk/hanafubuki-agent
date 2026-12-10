//! The peer's events into the interface's loop: each arrives with the peer's
//! session id and is handed on with this interface's, so every comparison the
//! widget makes holds. A dropped connection says so here too — the peer's
//! turns keep running, and reconnecting takes them back over.

use crate::agent_bridge::AgentReply;
use crate::app_event::AppEvent;
use std::{collections::BTreeMap, sync::Arc};

use hanafubuki_agent::{AgentEvent, RemoteEvent};

use super::Remote;

/// Puts the peer's events into the interface's own event channel, with the
/// local id of the session each belongs to.
pub(crate) fn forward(
    mut events: tokio::sync::broadcast::Receiver<RemoteEvent>,
    ids: Arc<Remote>,
    sender: crate::app_event::AppEventSender,
) {
    tokio::spawn(async move {
        let send = |event: AppEvent| sender.send(AppEvent::Peer(ids.clone(), Box::new(event)));
        let mut consumed = BTreeMap::new();
        loop {
            let event = match events.recv().await {
                Ok(event) => event,
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                    for peer in ids.service.driven_session_ids() {
                        let after = consumed.get(&peer).copied();
                        let batch = ids.service.events(peer, after).await.and_then(|reply| {
                            serde_json::from_value::<hanafubuki_agent::AgentEventBatch>(reply)
                                .map_err(|e| e.to_string())
                        });
                        match batch {
                            Ok(batch) if batch.truncated => {
                                send(AppEvent::AgentReply(AgentReply::ReloadSession(
                                    ids.local_id(peer),
                                )));
                                consumed
                                    .insert(peer, batch.next_sequence.value().saturating_sub(1));
                            }
                            Ok(batch) => {
                                for event in batch.events {
                                    deliver(&ids, &mut consumed, event, &send);
                                }
                            }
                            Err(error) => send(AppEvent::AgentReply(AgentReply::Failed(error))),
                        }
                    }
                    continue;
                }
            };
            let RemoteEvent::SessionEvent { session_id, event } = event else {
                // A dropped connection is not the end of the work: the peer's
                // turns keep running, and reconnecting takes them back over.
                // Saying so is the difference between "your work is gone" and
                // "your view of it is".
                match event {
                    // The peer is stopping, or the connection is gone: either
                    // way no more events come until this side reconnects, and
                    // the turn it was waiting on is still running there. The
                    // interface has to be told, or it waits for a request that
                    // will only time out.
                    RemoteEvent::BackgroundChanged { session_id } => {
                        if let Ok(peer) = session_id.parse() {
                            send(crate::app_event::AppEvent::AgentBackground(
                                hanafubuki_agent::AgentBackgroundEvent::Changed {
                                    root: ids.local_id(peer),
                                },
                            ));
                        }
                    }
                    RemoteEvent::ServerShutdown { reason } => {
                        let why = reason.unwrap_or_else(|| "it shut down".to_string());
                        send(crate::app_event::AppEvent::AgentReply(
                            crate::agent_bridge::AgentReply::ConnectionLost,
                        ));
                        // Said plainly, because the line below stops waiting
                        // and would otherwise leave the reader wondering where
                        // the answer went.
                        send(crate::app_event::AppEvent::AgentReply(
                            crate::agent_bridge::AgentReply::Update(Box::new(
                                crate::agent_bridge::TurnUpdate::Notice(format!(
                                    "the peer's connection closed ({why}): whatever it was \
                                     running keeps going there, and `/remote` takes it back over"
                                )),
                            )),
                        ));
                    }
                    RemoteEvent::ConnectionLost { reason: _ } => {
                        send(crate::app_event::AppEvent::AgentReply(
                            crate::agent_bridge::AgentReply::ConnectionLost,
                        ));
                        send(crate::app_event::AppEvent::AgentReply(
                            crate::agent_bridge::AgentReply::Update(Box::new(
                                crate::agent_bridge::TurnUpdate::Notice(
                                    "the peer's connection dropped: its turns keep running there, \
                                     and `/remote` takes them back over"
                                        .to_string(),
                                ),
                            )),
                        ));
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
                deliver(&ids, &mut consumed, event, &send);
            }
        }
    });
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
        hanafubuki_agent::AgentEventKind::ApprovalRequested { .. }
            | hanafubuki_agent::AgentEventKind::UserInputRequested { .. }
    ) {
        return;
    }
    event.session_id = remote.local_id(peer);
    send(AppEvent::Agent(Box::new(event)));
}
