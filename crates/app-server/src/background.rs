//! Background work belongs to the serving runtime across client connections.

use std::sync::Arc;

use hanafubuki_agent::{
    AgentApplicationService, AgentBackgroundEvent, AgentBackgroundEventSink, AgentEventSink,
    AgentWakeState,
};
use hanafubuki_agent_app_server_protocol::frame::Frame;
use hanafubuki_agent_app_server_protocol::method::METHOD_BACKGROUND_CHANGED;
use tokio::sync::mpsc;

use crate::{EventForwarder, Routes};

pub struct ServerBackground(mpsc::UnboundedReceiver<AgentBackgroundEvent>);

struct Sink(mpsc::UnboundedSender<AgentBackgroundEvent>);

impl AgentBackgroundEventSink for Sink {
    fn event(&self, event: AgentBackgroundEvent) {
        let _ = self.0.send(event);
    }
}

impl ServerBackground {
    pub fn channel() -> (Arc<dyn AgentBackgroundEventSink>, Self) {
        let (sender, receiver) = mpsc::unbounded_channel();
        (Arc::new(Sink(sender)), Self(receiver))
    }

    pub async fn run(mut self, agent: Arc<AgentApplicationService>, routes: Arc<Routes>) {
        let sink = EventForwarder::new(routes.clone(), agent.clone());
        while let Some(event) = self.0.recv().await {
            match event {
                AgentBackgroundEvent::Woken { session_id } => {
                    if agent
                        .background_status(session_id)
                        .is_ok_and(|status| status.wake == AgentWakeState::On)
                    {
                        if let Err(error) = agent
                            .submit_wake_turn_with_sink(session_id, sink.clone())
                            .await
                        {
                            log::debug!(
                                "session {session_id} could not start its wake turn: {error}"
                            );
                        }
                    }
                }
                AgentBackgroundEvent::Changed { root } => {
                    if let Some((outbound, _)) = routes.route(root.value()) {
                        let _ = outbound.send(Frame::notification(
                            METHOD_BACKGROUND_CHANGED,
                            Some(serde_json::json!({"sessionId":root.value()})),
                        ));
                    }
                }
                AgentBackgroundEvent::Child {
                    root,
                    session_id,
                    event,
                } => {
                    let terminal = event.kind.is_terminal();
                    routes.follow_child(session_id.value(), root.value());
                    sink.emit(*event);
                    if terminal {
                        routes.finish_child(session_id.value());
                    }
                }
            }
        }
    }
}
