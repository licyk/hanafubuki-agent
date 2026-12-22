//! Session model, mode, role, sandbox and permission settings.
use super::*;

impl AppServer {
    pub(super) fn set_instructions_file(&self, params: Option<Value>) -> Result<Value, RpcError> {
        let p: hanafubuki_agent_app_server_protocol::payload::SessionInstructionsParams =
            decode(params)?;
        to_value(
            self.agent
                .set_session_instructions_file(
                    self.controlled(p.session_id)?,
                    hanafubuki_agent::AgentGeneration::new(p.expected.generation),
                    hanafubuki_agent::AgentRevision::new(p.expected.revision),
                    &p.file,
                )
                .map_err(RpcError::internal)?,
        )
    }

    /// Switches the session to `model` on its own Provider, as `/model` does
    /// on this machine, and answers with the session as it now is.
    pub(super) async fn set_model(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: SessionSetModelParams = decode(params)?;
        let session_id = self.controlled(params.session_id)?;
        let (generation, revision) = match params.expected {
            Some(version) => (
                hanafubuki_agent::AgentGeneration::new(version.generation),
                hanafubuki_agent::AgentRevision::new(version.revision),
            ),
            None => {
                let current = self
                    .agent
                    .snapshot(session_id)
                    .map_err(|error| RpcError::internal(error.to_string()))?;
                (current.generation, current.revision)
            }
        };
        let snapshot = self
            .agent
            .set_session_model(hanafubuki_agent::AgentSessionModelSelectionRequest {
                session_id,
                generation,
                revision,
                provider_id: params.provider_id,
                model: params.model,
            })
            .await
            .map_err(|error| RpcError::internal(error.to_string()))?;
        to_value(snapshot)
    }

    /// Switches the session to `mode`, as `/mode` does on this machine.
    pub(super) fn set_mode(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: SessionSetModeParams = decode(params)?;
        let session_id = self.controlled(params.session_id)?;
        let mode = match params.mode.as_str() {
            "default" => hanafubuki_agent::AgentSessionMode::Default,
            "plan" => hanafubuki_agent::AgentSessionMode::Plan,
            other => {
                return Err(RpcError::invalid_params(
                    "mode",
                    format!("`{other}` is neither `default` nor `plan`"),
                ))
            }
        };
        let current = self
            .agent
            .snapshot(session_id)
            .map_err(|error| RpcError::internal(error.to_string()))?;
        let snapshot = self
            .agent
            .set_session_mode(session_id, current.generation, current.revision, mode)
            .map_err(|error| RpcError::internal(error.to_string()))?;
        to_value(snapshot)
    }

    /// Switches the session to `role`, as `/role` does on this machine.
    pub(super) async fn set_role(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: SessionSetRoleParams = decode(params)?;
        let session_id = self.controlled(params.session_id)?;
        let snapshot = self
            .agent
            .set_session_role(session_id, &params.role)
            .await
            .map_err(|error| RpcError::internal(error.to_string()))?;
        to_value(snapshot)
    }

    /// Sets the session's reasoning effort, as `/effort` does on this machine.
    pub(super) async fn set_effort(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: SessionSetEffortParams = decode(params)?;
        let session_id = self.controlled(params.session_id)?;
        let current = self
            .agent
            .snapshot(session_id)
            .map_err(|error| RpcError::internal(error.to_string()))?;
        let effort = params
            .effort
            .as_deref()
            .map(|effort| {
                serde_json::from_value(serde_json::Value::String(effort.to_string())).map_err(
                    |_| RpcError::invalid_params("effort", format!("`{effort}` is not an effort")),
                )
            })
            .transpose()?;
        let snapshot = self
            .agent
            .set_session_reasoning_effort(hanafubuki_agent::AgentSessionReasoningEffortRequest {
                session_id,
                generation: current.generation,
                revision: current.revision,
                effort,
            })
            .await
            .map_err(|error| RpcError::internal(error.to_string()))?;
        to_value(snapshot)
    }

    /// Sets who approves what the session's commands do, as `/permissions`
    /// does on this machine.
    pub(super) fn set_permission_mode(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: SessionSetPermissionModeParams = decode(params)?;
        let session_id = self.controlled(params.session_id)?;
        let mode = serde_json::from_value(serde_json::Value::String(params.mode.clone())).map_err(
            |_| {
                RpcError::invalid_params(
                    "mode",
                    format!("`{}` is not a permission mode", params.mode),
                )
            },
        )?;
        self.agent
            .set_session_permission_mode(session_id, mode)
            .map_err(|error| RpcError::internal(error.to_string()))?;
        Ok(Value::Object(serde_json::Map::new()))
    }

    /// Sets what those commands can reach.
    pub(super) fn set_sandbox_mode(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: SessionSetSandboxModeParams = decode(params)?;
        let session_id = self.controlled(params.session_id)?;
        let mode = serde_json::from_value(serde_json::Value::String(params.mode.clone())).map_err(
            |_| {
                RpcError::invalid_params("mode", format!("`{}` is not a sandbox mode", params.mode))
            },
        )?;
        self.agent
            .set_session_sandbox_mode(session_id, mode)
            .map_err(|error| RpcError::internal(error.to_string()))?;
        Ok(Value::Object(serde_json::Map::new()))
    }

    /// What `/permissions` reports of a session.
    pub(super) async fn permission_modes(
        &mut self,
        params: Option<Value>,
    ) -> Result<Value, RpcError> {
        let params: SessionIdParams = decode(params)?;
        let session_id = self.known(params.session_id)?;
        let read = |error: hanafubuki_agent::AgentError| RpcError::internal(error.to_string());
        let permission = self
            .agent
            .session_permission_mode(session_id)
            .map_err(read)?;
        let session_sandbox = self.agent.session_sandbox_mode(session_id).map_err(read)?;
        let settings = self
            .agent
            .settings_view()
            .await
            .map_err(RpcError::internal)?
            .settings;
        let status = self.agent.sandbox_status().map_err(read)?;
        let name =
            |value: serde_json::Value| value.as_str().map(str::to_string).unwrap_or_default();
        to_value(SessionPermissionModesResult {
            windows_setup: cfg!(windows),
            permission: permission
                .map(|mode| name(serde_json::to_value(mode).unwrap_or(serde_json::Value::Null))),
            configured: name(
                serde_json::to_value(settings.permission_mode).unwrap_or(serde_json::Value::Null),
            ),
            sandbox_override: session_sandbox
                .map(|mode| name(serde_json::to_value(mode).unwrap_or(serde_json::Value::Null))),
            sandbox: name(
                serde_json::to_value(
                    session_sandbox
                        .or(settings.sandbox_mode)
                        .unwrap_or_else(hanafubuki_agent::sandbox::platform_default_mode),
                )
                .unwrap_or(serde_json::Value::Null),
            ),
            sandbox_available: matches!(
                status,
                hanafubuki_agent::sandbox::SandboxStatus::Available { .. }
            ),
            sandbox_reason: match status {
                hanafubuki_agent::sandbox::SandboxStatus::Unavailable { reason } => Some(reason),
                _ => None,
            },
        })
    }

    /// Approves one retry of an action automatic review denied.
    pub(super) fn approve_denial(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: PermissionsApproveParams = decode(params)?;
        let session_id = self.controlled(params.session_id)?;
        self.agent
            .approve_denied_action(session_id, &params.review_id)
            .map_err(|error| RpcError::internal(error.to_string()))?;
        Ok(Value::Object(serde_json::Map::new()))
    }
}
