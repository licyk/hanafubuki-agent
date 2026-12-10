//! The peer's events into the interface's loop: each arrives with the peer's
//! session id and is handed on with this interface's, so every comparison the
//! widget makes holds. A dropped connection says so here too — the peer's
//! turns keep running, and reconnecting takes them back over.

use std::sync::Arc;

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
        loop {
            let event = match events.recv().await {
                Ok(event) => event,
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                    let failures = ids.service.resume_driven().await;
                    for (_, reason) in failures {
                        sender.send(crate::app_event::AppEvent::AgentReply(
                            crate::agent_bridge::AgentReply::Failed(reason),
                        ));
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
                            sender.send(crate::app_event::AppEvent::AgentBackground(
                                hanafubuki_agent::AgentBackgroundEvent::Changed {
                                    root: ids.local_id(peer),
                                },
                            ));
                        }
                    }
                    RemoteEvent::ServerShutdown { reason } => {
                        let why = reason.unwrap_or_else(|| "it shut down".to_string());
                        sender.send(crate::app_event::AppEvent::AgentReply(
                            crate::agent_bridge::AgentReply::ConnectionLost,
                        ));
                        // Said plainly, because the line below stops waiting
                        // and would otherwise leave the reader wondering where
                        // the answer went.
                        sender.send(crate::app_event::AppEvent::AgentReply(
                            crate::agent_bridge::AgentReply::Update(Box::new(
                                crate::agent_bridge::TurnUpdate::Notice(format!(
                                    "the peer's connection closed ({why}): whatever it was \
                                     running keeps going there, and `/remote` takes it back over"
                                )),
                            )),
                        ));
                    }
                    RemoteEvent::ConnectionLost { reason: _ } => {
                        sender.send(crate::app_event::AppEvent::AgentReply(
                            crate::agent_bridge::AgentReply::ConnectionLost,
                        ));
                        sender.send(crate::app_event::AppEvent::AgentReply(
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
            let Ok(mut event) = serde_json::from_value::<AgentEvent>(event) else {
                continue;
            };
            // The peer's id is rewritten to the one the interface knows, so
            // every comparison the widget makes holds.
            event.session_id = ids.local_id(peer);
            sender.send(crate::app_event::AppEvent::Agent(Box::new(event)));
        }
    });
}
