use super::{BackendFuture, Local, Remote};
use hanafubuki_agent::{
    AgentEventSink, AgentGeneration, AgentSessionId, AgentTurnAccepted, AgentTurnId,
    AgentTurnRequest,
};
use hanafubuki_agent_app_server_protocol::payload::{
    SessionPromptResult, SessionShellParams, TurnIdentity,
};
use std::sync::Arc;

pub trait TurnBackend {
    /// Starts a turn; its progress arrives as events.
    fn submit_turn(
        &self,
        session_id: AgentSessionId,
        input: AgentTurnRequest,
        sink: Arc<dyn AgentEventSink>,
    ) -> BackendFuture<'_, AgentTurnAccepted>;

    /// Puts `text` to the turn that is running.
    fn steer_turn(
        &self,
        session_id: AgentSessionId,
        turn_id: AgentTurnId,
        generation: AgentGeneration,
        text: String,
        images: Vec<hanafubuki_agent::DesktopAgentImageInput>,
        sink: Arc<dyn AgentEventSink>,
    ) -> BackendFuture<'_, (u64, u64)>;

    /// Stops the turn that is running.
    fn cancel_turn(
        &self,
        session_id: AgentSessionId,
        turn_id: AgentTurnId,
        generation: AgentGeneration,
    ) -> BackendFuture<'_, ()>;

    fn shell(
        &self,
        session_id: AgentSessionId,
        turn: Option<AgentTurnAccepted>,
        command: String,
        sink: Arc<dyn AgentEventSink>,
    ) -> BackendFuture<'_, AgentTurnAccepted>;
}
impl TurnBackend for Local {
    fn submit_turn(
        &self,
        session_id: AgentSessionId,
        input: AgentTurnRequest,
        sink: Arc<dyn AgentEventSink>,
    ) -> BackendFuture<'_, AgentTurnAccepted> {
        Box::pin(async move {
            self.agent
                .submit_turn_with_sink(session_id, input, sink)
                .await
        })
    }

    fn steer_turn(
        &self,
        session_id: AgentSessionId,
        turn_id: AgentTurnId,
        generation: AgentGeneration,
        text: String,
        images: Vec<hanafubuki_agent::DesktopAgentImageInput>,
        sink: Arc<dyn AgentEventSink>,
    ) -> BackendFuture<'_, (u64, u64)> {
        Box::pin(async move {
            self.agent
                .steer_turn_with_sink(
                    session_id,
                    turn_id,
                    generation,
                    hanafubuki_agent::AgentSteeringRequest {
                        text,
                        images,
                        host: Default::default(),
                    },
                    sink,
                )
                .await
                .map(|accepted| (accepted.sequence.value(), accepted.revision.value()))
        })
    }

    fn cancel_turn(
        &self,
        session_id: AgentSessionId,
        turn_id: AgentTurnId,
        generation: AgentGeneration,
    ) -> BackendFuture<'_, ()> {
        Box::pin(async move {
            self.agent
                .cancel_turn(session_id, turn_id, generation)
                .await
                .map(|_| ())
                .map_err(|error| error.to_string())
        })
    }

    fn shell(
        &self,
        session_id: AgentSessionId,
        turn: Option<AgentTurnAccepted>,
        command: String,
        sink: Arc<dyn AgentEventSink>,
    ) -> BackendFuture<'_, AgentTurnAccepted> {
        Box::pin(async move {
            if let Some(turn) = turn {
                self.agent
                    .run_user_shell_command_in_turn(turn, command, sink)
                    .await?;
                Ok(turn)
            } else {
                self.agent
                    .submit_user_shell_command_with_sink(session_id, command, sink)
                    .await
            }
        })
    }
}
impl TurnBackend for Remote {
    fn submit_turn(
        &self,
        session_id: AgentSessionId,
        input: hanafubuki_agent::AgentTurnRequest,
        _sink: Arc<dyn AgentEventSink>,
    ) -> BackendFuture<'_, AgentTurnAccepted> {
        let peer = self.peer_of(session_id);
        Box::pin(async move {
            let receipt = self.service.prompt(peer?, &input.text).await?;
            Ok(AgentTurnAccepted {
                session_id,
                turn_id: AgentTurnId::new(
                    receipt
                        .turn_id
                        .parse()
                        .map_err(|_| "invalid turn id in server receipt")?,
                ),
                generation: AgentGeneration::new(receipt.generation),
            })
        })
    }

    fn steer_turn(
        &self,
        session_id: AgentSessionId,
        turn_id: AgentTurnId,
        generation: AgentGeneration,
        text: String,
        _images: Vec<hanafubuki_agent::DesktopAgentImageInput>,
        _sink: Arc<dyn AgentEventSink>,
    ) -> BackendFuture<'_, (u64, u64)> {
        let peer = self.peer_of(session_id);
        let turn = hanafubuki_agent_app_server_protocol::payload::TurnIdentity {
            turn_id: turn_id.to_string(),
            generation: generation.value(),
        };
        Box::pin(async move { self.service.steer_turn(peer?, &text, Some(turn)).await })
    }

    fn cancel_turn(
        &self,
        session_id: AgentSessionId,
        turn_id: AgentTurnId,
        generation: AgentGeneration,
    ) -> BackendFuture<'_, ()> {
        let peer = self.peer_of(session_id);
        let turn = hanafubuki_agent_app_server_protocol::payload::TurnIdentity {
            turn_id: turn_id.to_string(),
            generation: generation.value(),
        };
        Box::pin(async move { self.service.cancel_turn(peer?, Some(turn)).await })
    }

    fn shell(
        &self,
        session_id: AgentSessionId,
        turn: Option<AgentTurnAccepted>,
        command: String,
        _sink: Arc<dyn AgentEventSink>,
    ) -> BackendFuture<'_, AgentTurnAccepted> {
        Box::pin(async move {
            let params = SessionShellParams {
                session_id: self.peer_of(session_id)?,
                command,
                turn: turn.map(|t| TurnIdentity {
                    turn_id: t.turn_id.to_string(),
                    generation: t.generation.value(),
                }),
            };
            let result: SessionPromptResult = self
                .service
                .request(
                    hanafubuki_agent_app_server_protocol::method::METHOD_SESSION_SHELL,
                    &params,
                )
                .await?;
            Ok(AgentTurnAccepted {
                session_id,
                turn_id: AgentTurnId::new(
                    result
                        .turn_id
                        .parse()
                        .map_err(|_| "invalid turn id in server receipt")?,
                ),
                generation: AgentGeneration::new(result.generation),
            })
        })
    }
}
