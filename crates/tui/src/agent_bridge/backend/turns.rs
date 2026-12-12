#[cfg(test)]
use super::Local;
use super::{BackendFuture, Remote};
use crate::user_message::UserMessage;
use hanafubuki_agent_app_server_protocol::payload::{
    SessionShellParams, SessionShellResult, TurnIdentity,
};
use hanafubuki_agent_app_server_protocol::plan::{ImplementPlanParams, PlanTarget};
use hanafubuki_agent_app_server_protocol::{
    method,
    payload::{SessionSteerParams, SessionSteerResult},
};
use hanafubuki_agent_session_types::{
    AgentEventSink, AgentGeneration, AgentSessionId, AgentTurnAccepted, AgentTurnId,
};
use std::sync::Arc;

pub enum ShellOutcome {
    Finished,
    Rejected(String),
    Cancelled,
    Failed(String),
}

pub trait TurnBackend {
    fn implement_plan(
        &self,
        request: hanafubuki_agent_session_types::AgentPlanImplementationRequest,
        target: PlanTarget,
        sink: Arc<dyn AgentEventSink>,
    ) -> BackendFuture<'_, AgentTurnAccepted>;

    /// Starts a turn; its progress arrives as events.
    fn submit_turn(
        &self,
        session_id: AgentSessionId,
        operation: uuid::Uuid,
        input: UserMessage,
        shell: bool,
        sink: Arc<dyn AgentEventSink>,
    ) -> BackendFuture<'_, AgentTurnAccepted>;

    /// Puts `text` to the turn that is running.
    fn steer_turn(
        &self,
        session_id: AgentSessionId,
        turn_id: AgentTurnId,
        generation: AgentGeneration,
        input: UserMessage,
        sink: Arc<dyn AgentEventSink>,
    ) -> BackendFuture<'_, Option<u64>>;

    /// Stops the turn that is running.
    fn cancel_turn(
        &self,
        session_id: AgentSessionId,
        turn_id: AgentTurnId,
        generation: AgentGeneration,
    ) -> BackendFuture<'_, ()>;

    fn compact(
        &self,
        session_id: AgentSessionId,
        generation: AgentGeneration,
        revision: hanafubuki_agent_session_types::AgentRevision,
        sink: Arc<dyn AgentEventSink>,
    ) -> BackendFuture<'_, ()>;

    fn shell(
        &self,
        turn: AgentTurnAccepted,
        operation: uuid::Uuid,
        command: String,
        sink: Arc<dyn AgentEventSink>,
    ) -> BackendFuture<'_, ShellOutcome>;
}
#[cfg(test)]
impl TurnBackend for Local {
    fn implement_plan(
        &self,
        request: hanafubuki_agent_session_types::AgentPlanImplementationRequest,
        target: PlanTarget,
        sink: Arc<dyn AgentEventSink>,
    ) -> BackendFuture<'_, AgentTurnAccepted> {
        Box::pin(async move {
            match target {
                PlanTarget::Current => {
                    self.agent
                        .submit_plan_implementation_with_sink(request, sink)
                        .await
                }
                PlanTarget::Fresh => {
                    let (session, text) = self
                        .agent
                        .create_plan_implementation_session(request)
                        .await?;
                    self.agent
                        .submit_turn_with_sink(
                            session.id,
                            hanafubuki_agent::AgentTurnRequest {
                                text,
                                ..Default::default()
                            },
                            sink,
                        )
                        .await
                        .map_err(|why| {
                            format!(
                                "session {} was created but implementation did not start: {why}",
                                session.id
                            )
                        })
                }
            }
        })
    }

    fn submit_turn(
        &self,
        session_id: AgentSessionId,
        _operation: uuid::Uuid,
        input: UserMessage,
        shell: bool,
        sink: Arc<dyn AgentEventSink>,
    ) -> BackendFuture<'_, AgentTurnAccepted> {
        Box::pin(async move {
            if shell {
                let command = super::inputs::shell_command(&input)?;
                return self
                    .agent
                    .submit_user_shell_command_with_sink(session_id, command, sink)
                    .await;
            }
            let request = hanafubuki_agent::AgentTurnRequest {
                images: input.request_images(),
                text: input.text,
                skills: Vec::new(),
                host: Default::default(),
            };
            self.agent
                .submit_turn_with_sink(session_id, request, sink)
                .await
        })
    }

    fn steer_turn(
        &self,
        session_id: AgentSessionId,
        turn_id: AgentTurnId,
        generation: AgentGeneration,
        input: UserMessage,
        sink: Arc<dyn AgentEventSink>,
    ) -> BackendFuture<'_, Option<u64>> {
        Box::pin(async move {
            Ok(self
                .agent
                .steer_turn_with_sink(
                    session_id,
                    turn_id,
                    generation,
                    hanafubuki_agent::AgentSteeringRequest {
                        images: input.request_images(),
                        text: input.text,
                        host: Default::default(),
                    },
                    sink,
                )
                .await
                .ok()
                .map(|accepted| accepted.sequence.value()))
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

    fn compact(
        &self,
        session_id: AgentSessionId,
        generation: AgentGeneration,
        revision: hanafubuki_agent_session_types::AgentRevision,
        sink: Arc<dyn AgentEventSink>,
    ) -> BackendFuture<'_, ()> {
        Box::pin(async move {
            self.agent
                .compact_session_with_sink(session_id, generation, revision, sink)
                .await
                .map(|_| ())
                .map_err(|e| e.to_string())
        })
    }

    fn shell(
        &self,
        turn: AgentTurnAccepted,
        operation: uuid::Uuid,
        command: String,
        sink: Arc<dyn AgentEventSink>,
    ) -> BackendFuture<'_, ShellOutcome> {
        Box::pin(async move {
            use hanafubuki_agent::AgentError;
            Ok(
                match self
                    .agent
                    .run_user_shell_operation(turn, Some(&operation.to_string()), command, sink)
                    .await
                {
                    Ok(_) => ShellOutcome::Finished,
                    Err(
                        error @ (AgentError::TurnNotRunning
                        | AgentError::StaleGeneration
                        | AgentError::InvalidInput(_)),
                    ) => ShellOutcome::Rejected(error.to_string()),
                    Err(AgentError::Cancelled) => ShellOutcome::Cancelled,
                    Err(error) => ShellOutcome::Failed(error.to_string()),
                },
            )
        })
    }
}
impl TurnBackend for Remote {
    fn implement_plan(
        &self,
        request: hanafubuki_agent_session_types::AgentPlanImplementationRequest,
        target: PlanTarget,
        _sink: Arc<dyn AgentEventSink>,
    ) -> BackendFuture<'_, AgentTurnAccepted> {
        Box::pin(async move {
            let result = self
                .service
                .implement_plan(&ImplementPlanParams {
                    session_id: self.peer_of(request.session_id)?,
                    generation: request.generation.value(),
                    revision: request.revision.value(),
                    message_id: request.message_id.value(),
                    target,
                })
                .await?;
            Ok(AgentTurnAccepted {
                session_id: self.local_id(result.session_id),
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

    fn submit_turn(
        &self,
        session_id: AgentSessionId,
        operation: uuid::Uuid,
        input: UserMessage,
        shell: bool,
        _sink: Arc<dyn AgentEventSink>,
    ) -> BackendFuture<'_, AgentTurnAccepted> {
        Box::pin(async move {
            self.admit_message(session_id, operation, input, shell)
                .await
        })
    }

    fn steer_turn(
        &self,
        session_id: AgentSessionId,
        turn_id: AgentTurnId,
        generation: AgentGeneration,
        input: UserMessage,
        _sink: Arc<dyn AgentEventSink>,
    ) -> BackendFuture<'_, Option<u64>> {
        let peer = self.peer_of(session_id);
        let turn = hanafubuki_agent_app_server_protocol::payload::TurnIdentity {
            turn_id: turn_id.to_string(),
            generation: generation.value(),
        };
        Box::pin(async move {
            let session_id = peer?;
            let images = self.images(session_id, input.images).await?;
            let result = self
                .service
                .request_operation::<_, SessionSteerResult>(
                    method::METHOD_SESSION_STEER,
                    &SessionSteerParams {
                        session_id,
                        turn: Some(turn),
                        text: input.text,
                        images,
                    },
                )
                .await?;
            Ok(result.ok().map(|receipt| receipt.sequence))
        })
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

    fn compact(
        &self,
        session_id: AgentSessionId,
        generation: AgentGeneration,
        revision: hanafubuki_agent_session_types::AgentRevision,
        _sink: Arc<dyn AgentEventSink>,
    ) -> BackendFuture<'_, ()> {
        Box::pin(async move {
            use hanafubuki_agent_app_server_protocol::payload::{
                SessionVersion, VersionedSessionParams,
            };
            let params = VersionedSessionParams {
                session_id: self.peer_of(session_id)?,
                expected: SessionVersion {
                    generation: generation.value(),
                    revision: revision.value(),
                },
            };
            self.service
                .request::<_, hanafubuki_agent_session_types::AgentCompactionOutcome>(
                    method::METHOD_SESSION_COMPACT,
                    &params,
                )
                .await
                .map(|_| ())
        })
    }

    fn shell(
        &self,
        turn: AgentTurnAccepted,
        operation: uuid::Uuid,
        command: String,
        _sink: Arc<dyn AgentEventSink>,
    ) -> BackendFuture<'_, ShellOutcome> {
        Box::pin(async move {
            let session_id = turn.session_id;
            let params = SessionShellParams {
                operation_id: Some(operation.to_string()),
                session_id: self.peer_of(session_id)?,
                command,
                turn: Some(TurnIdentity {
                    turn_id: turn.turn_id.to_string(),
                    generation: turn.generation.value(),
                }),
            };
            use hanafubuki_agent_app_server_protocol::error;
            let response = self
                .service
                .request_operation::<_, SessionShellResult>(method::METHOD_SESSION_SHELL, &params)
                .await;
            let result = match response {
                Ok(Ok(receipt))
                    if receipt.turn.turn_id == turn.turn_id.to_string()
                        && receipt.turn.generation == turn.generation.value() =>
                {
                    ShellOutcome::Finished
                }
                Ok(Ok(_)) => return Err("the server confirmed a different turn".into()),
                Ok(Err(e)) => match e.code {
                    Some(
                        error::INPUT_NOT_ACCEPTED | error::NOT_AUTHORIZED | error::INVALID_PARAMS,
                    ) => ShellOutcome::Rejected(e.to_string()),
                    Some(error::OPERATION_CANCELLED) => ShellOutcome::Cancelled,
                    _ => ShellOutcome::Failed(e.to_string()),
                },
                Err(e) => return Err(e),
            };
            Ok(result)
        })
    }
}
