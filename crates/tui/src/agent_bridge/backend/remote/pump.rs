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

/// Puts the peer's events into the interface's own event channel, with the
/// local id of the session each belongs to.
pub(crate) fn forward(
    mut events: tokio::sync::broadcast::Receiver<RemoteEvent>,
    ids: Arc<Remote>,
    sender: crate::app_event::AppEventSender,
) {
    tokio::spawn(async move {
        let backend: Arc<dyn super::AgentBackend> = ids.clone();
        let sender = sender.untagged().for_backend(&backend);
        let send = |event| sender.send(event);
        let mut consumed = BTreeMap::new();
        loop {
            let event = match events.recv().await {
                Ok(event) => event,
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                    for peer in ids.service.driven_session_ids() {
                        catch_up(&ids, peer, &mut consumed, &send).await;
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
                        if let (Ok(peer), Ok(row)) =
                            (session_id.parse(), serde_json::from_value(receipt))
                        {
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
                    RemoteEvent::ServerShutdown { reason } => {
                        consumed.clear();
                        send(AppEvent::AgentStatusChanged);
                        let reason =
                            reason.map_or_else(String::new, |reason| format!(" ({reason})"));
                        disconnected(&send, format!("the server is shutting down{reason}. Reconnect after it restarts to inspect the session."));
                    }
                    RemoteEvent::ExtensionsChanged => match ids.service.extension_catalog().await {
                        Ok(catalog) => send(AppEvent::ExtensionCatalog(catalog)),
                        Err(error) => send(AppEvent::AgentReply(AgentReply::Failed(error))),
                    },
                    RemoteEvent::ConnectionLost { .. } => {
                        // A replacement daemon can reuse the session id but
                        // starts a fresh event journal. Resume reloads history.
                        consumed.clear();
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
                // Monitor and turn workers can publish in a different order
                // from their commits. Read the gap before advancing the cursor.
                if consumed
                    .get(&peer)
                    .is_some_and(|last| event.sequence.value() > last.saturating_add(1))
                {
                    catch_up(&ids, peer, &mut consumed, &send).await;
                }
                deliver(&ids, &mut consumed, event, &send);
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
