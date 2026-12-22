use super::*;
use hanafubuki_agent_app_server_protocol::payload::{SessionCancelParams, TurnIdentity};

impl AppServer {
    pub(super) fn shell(
        &self,
        id: hanafubuki_agent_app_server_protocol::RequestId,
        params: Option<Value>,
    ) -> Result<(), RpcError> {
        let params: hanafubuki_agent_app_server_protocol::payload::SessionShellParams =
            decode(params)?;
        let session_id = self.controlled(params.session_id)?;
        let turn = params
            .turn
            .map(|turn| -> Result<_, RpcError> {
                Ok(hanafubuki_agent::AgentTurnAccepted {
                    session_id,
                    turn_id: parse_turn(&turn.turn_id)?,
                    generation: parse_generation(turn.generation)?,
                })
            })
            .transpose()?;
        let agent = self.agent.clone();
        let sink = self.sink();
        self.spawn_work(id, async move {
            use hanafubuki_agent::AgentError;
            use hanafubuki_agent_app_server_protocol::{error, payload::SessionShellResult};
            let (receipt, call_id) = match turn {
                Some(turn) => {
                    let call_id = agent
                        .run_user_shell_operation(
                            turn,
                            params.operation_id.as_deref(),
                            params.command,
                            sink,
                        )
                        .await
                        .map_err(|e| {
                            let code = match e {
                                AgentError::StaleGeneration
                                | AgentError::TurnNotRunning
                                | AgentError::InvalidInput(_) => error::INPUT_NOT_ACCEPTED,
                                AgentError::Cancelled => error::OPERATION_CANCELLED,
                                _ => error::INTERNAL_ERROR,
                            };
                            RpcError::new(code, e.to_string())
                        })?;
                    (turn, Some(call_id))
                }
                None => (
                    agent
                        .submit_user_shell_command_with_sink(session_id, params.command, sink)
                        .await
                        .map_err(RpcError::internal)?,
                    None,
                ),
            };
            to_value(SessionShellResult {
                turn: SessionPromptResult {
                    turn_id: receipt.turn_id.to_string(),
                    generation: receipt.generation.value(),
                },
                call_id,
            })
        })
    }

    pub(super) fn compact(
        &self,
        id: hanafubuki_agent_app_server_protocol::RequestId,
        params: Option<Value>,
    ) -> Result<(), RpcError> {
        let params: hanafubuki_agent_app_server_protocol::payload::VersionedSessionParams =
            decode(params)?;
        let session = self.controlled(params.session_id)?;
        let agent = self.agent.clone();
        let sink = self.sink();
        self.spawn_work(id, async move {
            let result = agent
                .compact_session_with_sink(
                    session,
                    hanafubuki_agent::AgentGeneration::new(params.expected.generation),
                    hanafubuki_agent::AgentRevision::new(params.expected.revision),
                    sink,
                )
                .await
                .map_err(|error| RpcError::internal(error.to_string()))?;
            to_value(result)
        })
    }

    pub(super) fn spawn_work(
        &self,
        id: hanafubuki_agent_app_server_protocol::RequestId,
        work: impl std::future::Future<Output = Result<Value, RpcError>> + Send + 'static,
    ) -> Result<(), RpcError> {
        let admission = self
            .shutdown
            .as_ref()
            .map(|stop| {
                stop.admit()
                    .ok_or_else(|| RpcError::internal("the server is draining"))
            })
            .transpose()?;
        self.spawn_admitted(id, admission, work)
    }

    pub(super) fn spawn_cleanup(
        &self,
        id: hanafubuki_agent_app_server_protocol::RequestId,
        work: impl std::future::Future<Output = Result<Value, RpcError>> + Send + 'static,
    ) -> Result<(), RpcError> {
        let admission = self.shutdown.as_ref().map(|stop| stop.admit_cleanup());
        self.spawn_admitted(id, admission, work)
    }

    fn spawn_admitted(
        &self,
        id: hanafubuki_agent_app_server_protocol::RequestId,
        admission: Option<crate::shutdown::Admission>,
        work: impl std::future::Future<Output = Result<Value, RpcError>> + Send + 'static,
    ) -> Result<(), RpcError> {
        let outbound = self
            .outbound
            .clone()
            .ok_or_else(|| RpcError::internal("the connection is closed"))?;
        tokio::spawn(async move {
            let _admission = admission;
            let frame = match work.await {
                Ok(result) => Frame::response(id, result),
                Err(error) => Frame::error(id, error),
            };
            let _ = outbound.send(frame);
        });
        Ok(())
    }

    fn target_turn(
        &self,
        session: AgentSessionId,
        requested: Option<TurnIdentity>,
    ) -> Result<(AgentTurnId, hanafubuki_agent::AgentGeneration), RpcError> {
        if let Some(turn) = requested {
            return Ok((
                parse_turn(&turn.turn_id)?,
                parse_generation(turn.generation)?,
            ));
        }
        let turn = self
            .agent
            .snapshot(session)
            .map_err(|error| RpcError::internal(error.to_string()))?
            .turn
            .filter(|turn| !turn.phase.is_terminal())
            .ok_or_else(|| RpcError::invalid_params("sessionId", "the session runs no turn"))?;
        Ok((turn.id, turn.generation))
    }

    pub(super) async fn implement_plan(
        &mut self,
        params: Option<Value>,
    ) -> Result<Value, RpcError> {
        use hanafubuki_agent_app_server_protocol::plan::{
            ImplementPlanParams, ImplementPlanResult, PlanTarget,
        };
        let params: ImplementPlanParams = decode(params)?;
        let request = hanafubuki_agent::AgentPlanImplementationRequest {
            session_id: self.controlled(params.session_id)?,
            generation: hanafubuki_agent::AgentGeneration::new(params.generation),
            revision: hanafubuki_agent::AgentRevision::new(params.revision),
            message_id: hanafubuki_agent::AgentMessageId::new(params.message_id),
        };
        let accepted = match params.target {
            PlanTarget::Current => self
                .agent
                .submit_plan_implementation_with_sink(request, self.sink())
                .await
                .map_err(RpcError::internal)?,
            PlanTarget::Fresh => {
                let (session, text) = self
                    .agent
                    .create_plan_implementation_session(request)
                    .await
                    .map_err(RpcError::internal)?;
                self.hold(session.id);
                self.agent
                    .submit_turn_with_sink(
                        session.id,
                        AgentTurnRequest {
                            text,
                            ..Default::default()
                        },
                        self.sink(),
                    )
                    .await
                    .map_err(|why| {
                        let mut error = RpcError::internal(format!(
                            "session {} was created but implementation did not start: {why}",
                            session.id
                        ));
                        error.data = Some(serde_json::json!({"sessionId":session.id.value()}));
                        error
                    })?
            }
        };
        self.status(accepted.session_id.value(), SessionStatus::Running);
        to_value(ImplementPlanResult {
            session_id: accepted.session_id.value(),
            turn_id: accepted.turn_id.to_string(),
            generation: accepted.generation.value(),
        })
    }

    pub(super) async fn prompt(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: SessionPromptParams = decode(params)?;
        let session_id = self.controlled(params.session_id)?;
        let sink = self.sink();
        let accepted = self
            .agent
            .submit_turn_with_sink(session_id, message(params.content_blocks)?, sink)
            .await
            .map_err(RpcError::internal)?;
        self.status(params.session_id, SessionStatus::Running);
        to_value(SessionPromptResult {
            turn_id: accepted.turn_id.to_string(),
            generation: accepted.generation.value(),
        })
    }

    pub(super) async fn steer(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: SessionSteerParams = decode(params)?;
        let session_id = self.controlled(params.session_id)?;
        let (turn_id, generation) = self.target_turn(session_id, params.turn)?;
        let sink = self.sink();
        // `Ok` is the acceptance: a steering the turn would not take is an
        // error, so reaching here means it was queued.
        let accepted = self
            .agent
            .steer_turn_with_sink(
                session_id,
                turn_id,
                generation,
                hanafubuki_agent::AgentSteeringRequest {
                    text: params.text,
                    images: params
                        .images
                        .into_iter()
                        .map(super::images::input)
                        .collect::<Result<_, _>>()?,
                    host: Default::default(),
                },
                sink,
            )
            .await
            .map_err(RpcError::internal)?;
        to_value(SessionSteerResult {
            accepted: true,
            sequence: accepted.sequence.value(),
            revision: accepted.revision.value(),
        })
    }

    pub(super) async fn cancel(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: SessionCancelParams = decode(params)?;
        let session_id = self.controlled(params.session_id)?;
        let (turn_id, generation) = self.target_turn(session_id, params.turn)?;
        self.agent
            .cancel_turn(session_id, turn_id, generation)
            .await
            .map_err(|error| RpcError::internal(error.to_string()))?;
        self.status(params.session_id, SessionStatus::Idle);
        Ok(Value::Object(serde_json::Map::new()))
    }
}

pub(super) fn message(blocks: Vec<ContentBlock>) -> Result<AgentTurnRequest, RpcError> {
    let mut text = Vec::new();
    let mut images = Vec::new();
    for block in blocks {
        match block {
            ContentBlock::Text { text: value } => text.push(value),
            ContentBlock::Image { image } => images.push(super::images::input(image)?),
        }
    }
    Ok(AgentTurnRequest {
        text: text.join("\n"),
        images,
        skills: Vec::new(),
        host: Default::default(),
    })
}
