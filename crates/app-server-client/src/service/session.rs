//! What a session of the peer's is and does: its lifecycle, the four things
//! that narrow it, its permissions, and the goal it works toward. They sit
//! apart from the connection because they are the session's own surface; the
//! connection's is the frames.

use serde_json::Value;

use crate::connection;
use crate::protocol;

use super::RemoteAgentService;

impl RemoteAgentService {
    pub async fn implement_plan(
        &self,
        params: &hanafubuki_agent_app_server_protocol::plan::ImplementPlanParams,
    ) -> Result<hanafubuki_agent_app_server_protocol::plan::ImplementPlanResult, String> {
        let result: hanafubuki_agent_app_server_protocol::plan::ImplementPlanResult = self
            .request(protocol::method::METHOD_SESSION_IMPLEMENT_PLAN, params)
            .await?;
        self.drive(result.session_id);
        Ok(result)
    }

    pub async fn resume(&self, session_id: u64) -> Result<Value, String> {
        self.resume_from(session_id, None).await
    }

    /// One page of the peer's sessions, as its resume picker lists them.
    pub async fn list_sessions(&self, request: Value) -> Result<Value, String> {
        let (shared, writer) = self.handle()?;
        connection::request(
            &shared,
            &writer,
            protocol::method::METHOD_SESSION_LIST,
            request,
            &self.config,
        )
        .await
    }

    /// Takes the session over and asks for what happened after
    /// `from_sequence`: the answer carries the snapshot and those events, so
    /// a reconnecting client catches up in one call.
    pub async fn resume_from(
        &self,
        session_id: u64,
        from_sequence: Option<u64>,
    ) -> Result<Value, String> {
        let (shared, writer) = self.handle()?;
        let params = serde_json::json!({
            "sessionId": session_id,
            "fromSequence": from_sequence,
        });
        let answer = connection::request(
            &shared,
            &writer,
            protocol::method::METHOD_SESSION_RESUME,
            params,
            &self.config,
        )
        .await?;
        // Taking a session over is what puts it on the reconnect list.
        self.drive(session_id);
        // Where the answer ended is where this client has followed the
        // session to, so a later reconnect resumes from there rather than
        // replaying what this call already carried.
        if let Some(next) = answer.get("nextSequence").and_then(Value::as_u64) {
            self.advance(session_id, next.saturating_sub(1));
        }
        Ok(answer)
    }

    /// Archives a session on the peer, so its resume picker shows it there.
    pub async fn archive(&self, session_id: u64) -> Result<(), String> {
        self.session_lifecycle(protocol::method::METHOD_SESSION_ARCHIVE, session_id)
            .await
    }

    /// `session/control`: shared (every subscriber may write) or exclusive
    /// (this connection becomes the controller, the other subscribers read).
    pub async fn set_session_control(
        &self,
        session_id: u64,
        mode: hanafubuki_agent_app_server_protocol::payload::SessionControlMode,
    ) -> Result<hanafubuki_agent_app_server_protocol::payload::SessionControlResult, String> {
        let (shared, writer) = self.handle()?;
        let params = hanafubuki_agent_app_server_protocol::payload::SessionControlParams {
            session_id,
            mode,
        };
        let params = serde_json::to_value(params)
            .map_err(|error| format!("the session control could not be encoded: {error}"))?;
        let answer = connection::request(
            &shared,
            &writer,
            protocol::method::METHOD_SESSION_CONTROL,
            params,
            &self.config,
        )
        .await?;
        serde_json::from_value(answer)
            .map_err(|error| format!("the session control answer was not understood: {error}"))
    }

    /// Restores an archived session.
    pub async fn restore(&self, session_id: u64) -> Result<(), String> {
        self.session_lifecycle(protocol::method::METHOD_SESSION_RESTORE, session_id)
            .await
    }

    /// Deletes a session and its children, for good.
    pub async fn delete(&self, session_id: u64) -> Result<(), String> {
        self.session_lifecycle(protocol::method::METHOD_SESSION_DELETE, session_id)
            .await
    }

    /// Forks the peer's session before `before_turn`, or at its head.
    pub async fn fork(&self, session_id: u64, before_turn: Option<&str>) -> Result<Value, String> {
        let (shared, writer) = self.handle()?;
        let params = serde_json::json!({
            "sessionId": session_id,
            "beforeTurnId": before_turn,
            "atHead": before_turn.is_none(),
        });
        connection::request(
            &shared,
            &writer,
            protocol::method::METHOD_SESSION_FORK,
            params,
            &self.config,
        )
        .await
    }

    /// The three calls that only name a session.
    async fn session_lifecycle(&self, method: &str, session_id: u64) -> Result<(), String> {
        let (shared, writer) = self.handle()?;
        let params = serde_json::to_value(protocol::SessionIdParams { session_id })
            .map_err(|error| format!("the session could not be encoded: {error}"))?;
        connection::request(&shared, &writer, method, params, &self.config)
            .await
            .map(|_| ())
    }

    /// The session's history from `from_sequence` on, which is how a client
    /// that reconnected reads what it missed.
    pub async fn events(
        &self,
        session_id: u64,
        from_sequence: Option<u64>,
    ) -> Result<Value, String> {
        let (shared, writer) = self.handle()?;
        let params = serde_json::json!({
            "sessionId": session_id,
            "fromSequence": from_sequence,
        });
        connection::request(
            &shared,
            &writer,
            protocol::method::METHOD_SESSION_EVENTS,
            params,
            &self.config,
        )
        .await
    }

    /// Creates a session on the server and returns its id.
    /// The session as the server has it, which is what the interface reads to
    /// fill its header after creating one.
    pub async fn snapshot(&self, session_id: u64) -> Result<Value, String> {
        let (shared, writer) = self.handle()?;
        let params = serde_json::to_value(protocol::SessionIdParams { session_id })
            .map_err(|error| format!("the snapshot could not be encoded: {error}"))?;
        connection::request(
            &shared,
            &writer,
            protocol::method::METHOD_SESSION_SNAPSHOT,
            params,
            &self.config,
        )
        .await
    }

    /// Switches a session to `model` on its own Provider, answering with the
    /// session as the peer now has it.
    pub async fn set_session_model(
        &self,
        session_id: u64,
        provider_id: &str,
        model: &str,
    ) -> Result<Value, String> {
        let (shared, writer) = self.handle()?;
        let params = serde_json::json!({
            "sessionId": session_id,
            "providerId": provider_id,
            "model": model,
        });
        connection::request(
            &shared,
            &writer,
            protocol::method::METHOD_SESSION_SET_MODEL,
            params,
            &self.config,
        )
        .await
    }

    /// Switches a session to `mode`, and to `role`, and sets its effort:
    /// each answers with the session as the peer now has it.
    pub async fn set_session_mode(&self, session_id: u64, mode: &str) -> Result<Value, String> {
        let (shared, writer) = self.handle()?;
        let params = serde_json::json!({ "sessionId": session_id, "mode": mode });
        connection::request(
            &shared,
            &writer,
            protocol::method::METHOD_SESSION_SET_MODE,
            params,
            &self.config,
        )
        .await
    }

    /// Sets the peer session's permission mode, as `/permissions` does where
    /// the session runs.
    pub async fn set_session_permission_mode(
        &self,
        session_id: u64,
        mode: &str,
    ) -> Result<(), String> {
        let (shared, writer) = self.handle()?;
        let params = serde_json::json!({ "sessionId": session_id, "mode": mode });
        connection::request(
            &shared,
            &writer,
            protocol::method::METHOD_SESSION_SET_PERMISSION_MODE,
            params,
            &self.config,
        )
        .await
        .map(|_| ())
    }

    /// Sets the peer session's sandbox mode.
    pub async fn set_session_sandbox_mode(
        &self,
        session_id: u64,
        mode: &str,
    ) -> Result<(), String> {
        let (shared, writer) = self.handle()?;
        let params = serde_json::json!({ "sessionId": session_id, "mode": mode });
        connection::request(
            &shared,
            &writer,
            protocol::method::METHOD_SESSION_SET_SANDBOX_MODE,
            params,
            &self.config,
        )
        .await
        .map(|_| ())
    }

    /// What the peer's session reports of its permissions: its own mode, the
    /// peer's configured one, and the sandbox in effect.
    pub async fn permission_modes(&self, session_id: u64) -> Result<Value, String> {
        let (shared, writer) = self.handle()?;
        let params = serde_json::json!({ "sessionId": session_id });
        connection::request(
            &shared,
            &writer,
            protocol::method::METHOD_SESSION_PERMISSION_MODES,
            params,
            &self.config,
        )
        .await
    }

    /// Approves one retry of an action the peer's automatic review denied.
    pub async fn approve_denied(&self, session_id: u64, review_id: &str) -> Result<(), String> {
        let (shared, writer) = self.handle()?;
        let params = serde_json::json!({ "sessionId": session_id, "reviewId": review_id });
        connection::request(
            &shared,
            &writer,
            protocol::method::METHOD_PERMISSIONS_APPROVE,
            params,
            &self.config,
        )
        .await
        .map(|_| ())
    }

    pub async fn set_session_role(&self, session_id: u64, role: &str) -> Result<Value, String> {
        let (shared, writer) = self.handle()?;
        let params = serde_json::json!({ "sessionId": session_id, "role": role });
        connection::request(
            &shared,
            &writer,
            protocol::method::METHOD_SESSION_SET_ROLE,
            params,
            &self.config,
        )
        .await
    }

    pub async fn set_session_effort(
        &self,
        session_id: u64,
        effort: Option<&str>,
    ) -> Result<Value, String> {
        let (shared, writer) = self.handle()?;
        let params = serde_json::json!({ "sessionId": session_id, "effort": effort });
        connection::request(
            &shared,
            &writer,
            protocol::method::METHOD_SESSION_SET_EFFORT,
            params,
            &self.config,
        )
        .await
    }

    /// The session's goal, if it has one; set, clear, pause and resume do
    /// what `/goal` does on this machine.
    pub async fn goal(&self, session_id: u64) -> Result<Value, String> {
        self.goal_call(
            protocol::method::METHOD_GOAL_GET,
            serde_json::json!({ "sessionId": session_id }),
        )
        .await
    }

    pub async fn set_goal(
        &self,
        session_id: u64,
        objective: &str,
        budgets: Value,
    ) -> Result<Value, String> {
        self.goal_call(
            protocol::method::METHOD_GOAL_SET,
            serde_json::json!({
                "sessionId": session_id,
                "objective": objective,
                "budgets": budgets,
            }),
        )
        .await
    }

    pub async fn clear_goal(&self, session_id: u64) -> Result<Value, String> {
        self.goal_call(
            protocol::method::METHOD_GOAL_CLEAR,
            serde_json::json!({ "sessionId": session_id }),
        )
        .await
    }

    pub async fn pause_goal(&self, session_id: u64) -> Result<Value, String> {
        self.goal_call(
            protocol::method::METHOD_GOAL_PAUSE,
            serde_json::json!({ "sessionId": session_id }),
        )
        .await
    }

    pub async fn resume_goal(&self, session_id: u64) -> Result<Value, String> {
        self.goal_call(
            protocol::method::METHOD_GOAL_RESUME,
            serde_json::json!({ "sessionId": session_id }),
        )
        .await
    }

    pub(super) async fn goal_call(&self, method: &str, params: Value) -> Result<Value, String> {
        let (shared, writer) = self.handle()?;
        connection::request(&shared, &writer, method, params, &self.config).await
    }
}
