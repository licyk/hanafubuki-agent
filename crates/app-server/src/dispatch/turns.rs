use super::*;
use hanafubuki_agent_app_server_protocol::payload::{SessionCancelParams, TurnIdentity};

impl AppServer {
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

    pub(super) async fn prompt(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: SessionPromptParams = decode(params)?;
        let session_id = self.known(params.session_id)?;
        let text = params
            .content_blocks
            .iter()
            .map(|block| match block {
                ContentBlock::Text { text } => text.as_str(),
            })
            .collect::<Vec<_>>()
            .join("\n");
        let sink = self.sink();
        let accepted = self
            .agent
            .submit_turn_with_sink(
                session_id,
                AgentTurnRequest {
                    text,
                    images: Vec::new(),
                    skills: Vec::new(),
                    host: Default::default(),
                },
                sink,
            )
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
        let session_id = self.known(params.session_id)?;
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
                    images: Vec::new(),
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
        let session_id = self.known(params.session_id)?;
        let (turn_id, generation) = self.target_turn(session_id, params.turn)?;
        self.agent
            .cancel_turn(session_id, turn_id, generation)
            .await
            .map_err(|error| RpcError::internal(error.to_string()))?;
        self.pending.clear();
        self.status(params.session_id, SessionStatus::Idle);
        Ok(Value::Object(serde_json::Map::new()))
    }
}
