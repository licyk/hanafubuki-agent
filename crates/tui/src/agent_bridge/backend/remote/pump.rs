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
            let Ok(event) = events.recv().await else {
                continue;
            };
            let RemoteEvent::SessionEvent { session_id, event } = event else {
                // A dropped connection is not the end of the work: the peer's
                // turns keep running, and reconnecting takes them back over.
                // Saying so is the difference between "your work is gone" and
                // "your view of it is".
                if matches!(event, RemoteEvent::ServerShutdown { .. }) {
                    sender.send(crate::app_event::AppEvent::AgentReply(
                        crate::agent_bridge::AgentReply::Update(Box::new(
                            crate::agent_bridge::TurnUpdate::Notice(
                                "the peer's connection dropped: its turns keep running there, \
                                 and `/remote` reconnects and takes them back over"
                                    .to_string(),
                            ),
                        )),
                    ));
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
