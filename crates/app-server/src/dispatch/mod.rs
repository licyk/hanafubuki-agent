//! The server: the calls a client makes, and the answers it gets.
//!
//! One loop reads the carrier's frames and dispatches each. Approvals and
//! questions travel the other way: a turn that needs one sends a request and
//! the loop keeps reading, so the client's answer arrives while the turn
//! waits rather than after it.

mod background;
mod images;
mod manage;
mod queries;
mod sessions;
mod turns;

use std::sync::Arc;

use hanafubuki_agent::{
    AgentApplicationService, AgentSessionId, AgentSessionMode, AgentTurnId, AgentTurnRequest,
    ApprovalRequestId, ApprovalUserDecision,
};
use hanafubuki_agent_app_server_protocol::error::{RpcError, PROTOCOL_VERSION};
use hanafubuki_agent_app_server_protocol::frame::Frame;
use hanafubuki_agent_app_server_protocol::method;
use hanafubuki_agent_app_server_protocol::payload::{
    ApprovalAnswer, ApprovalDecision, ClientCapabilities, ContentBlock, EditFromTurnParams,
    FsEntry, FsListDirectoriesParams, FsListParams, FsListResult, FsReadParams, FsReadResult,
    FsRootsParams, FsRootsResult, GoalSetParams, InitializeParams, InitializeResult,
    PermissionsApproveParams, QuestionAnswer, RecentMessagesParams, ServerInfo,
    SessionCreateParams, SessionCreateResult, SessionEventsParams, SessionForkParams,
    SessionForkResult, SessionIdParams, SessionListParams, SessionListSkillsParams,
    SessionPermissionModesResult, SessionPromptParams, SessionPromptResult, SessionResumeParams,
    SessionResumeResult, SessionSetEffortParams, SessionSetModeParams, SessionSetModelParams,
    SessionSetPermissionModeParams, SessionSetRoleParams, SessionSetSandboxModeParams,
    SessionStatus, SessionStatusParams, SessionSteerParams, SessionSteerResult,
    SessionWorkingDirectorySetParams, WorktreeBindParams, WorktreeCreateParams,
};
use serde::de::DeserializeOwned;
use serde_json::Value;
use tokio::sync::mpsc::UnboundedSender;

use crate::sink::EventForwarder;

/// What the server reports about itself at `initialize`.
pub struct AppServerOptions {
    pub server: ServerInfo,
}

/// The server over one connection.
pub struct AppServer {
    agent: Arc<AgentApplicationService>,
    options: AppServerOptions,
    uploads: images::Uploads,
    capabilities: ClientCapabilities,
    /// The carrier's sender, set when the connection is served: frames must
    /// leave by the carrier, so the server does not take one before it.
    outbound: Option<UnboundedSender<Frame>>,
    /// Set once the client asks the server to stop.
    stop: bool,
    /// The whole process's stop, when this connection is one of many: asking
    /// this connection to stop ends it, and asking the process ends all of
    /// them.
    shutdown: Option<Arc<crate::ShutdownSignal>>,
    /// The documents this connection follows, by the id it gave them. They
    /// live as long as the connection, which is the client's own scope.
    watches: std::collections::BTreeMap<String, hanafubuki_agent::AgentWorkspaceWatch>,
    /// Where each session's events go now, shared by every connection of this
    /// process: a turn outlives the one that started it.
    routes: Arc<crate::Routes>,
    /// This connection's own number, which is what a route is compared to.
    connection: u64,
}

impl AppServer {
    pub fn new(agent: Arc<AgentApplicationService>, options: AppServerOptions) -> Self {
        Self::over(agent, options, Arc::new(crate::Routes::new()), 1)
    }

    /// The server over one connection of a process that has more than one.
    /// `routes` is shared: a session another connection takes over is where
    /// its events go from then on. `connection` tells this one's routes from
    /// that one's.
    pub fn over(
        agent: Arc<AgentApplicationService>,
        options: AppServerOptions,
        routes: Arc<crate::Routes>,
        connection: u64,
    ) -> Self {
        Self::over_process(agent, options, routes, connection, None)
    }

    /// [`Self::over`], for a connection of a process that must be told when
    /// the whole process is asked to end: `shutdown` carries that request to
    /// whoever owns the listener.
    pub fn over_process(
        agent: Arc<AgentApplicationService>,
        options: AppServerOptions,
        routes: Arc<crate::Routes>,
        connection: u64,
        shutdown: Option<Arc<crate::ShutdownSignal>>,
    ) -> Self {
        Self {
            agent,
            options,
            uploads: Default::default(),
            capabilities: ClientCapabilities::default(),
            outbound: None,
            stop: false,
            shutdown,
            watches: std::collections::BTreeMap::new(),
            routes,
            connection,
        }
    }

    /// Serves one connection until its carrier stops, the client asks the
    /// server to shut down, or the carrier itself fails.
    pub async fn serve(&mut self, carrier: crate::transport::Carrier) -> Result<(), String> {
        let crate::transport::Carrier {
            mut inbound,
            outbound,
            running,
        } = carrier;
        self.outbound = Some(outbound);
        // The carrier's own work writes the frames this loop queues, and
        // reads the ones it hands over; it runs beside the loop for as long
        // as the connection lasts.
        let carrier_task = tokio::spawn(running);
        while let Some(frame) = inbound.recv().await {
            self.handle(frame).await;
            if self.stop {
                break;
            }
        }
        carrier_task.abort();
        // The connection is over: its sessions have nobody to send to until a
        // reconnecting client takes them back over.
        self.routes.release(self.connection);
        Ok(())
    }

    async fn handle(&mut self, frame: Frame) {
        let (id, method, params) = match frame {
            Frame::Request {
                id, method, params, ..
            } => (id, method, params),
            Frame::Notification { method, params, .. } => {
                match method.as_str() {
                    method::METHOD_APPROVAL_ANSWER => {
                        let _ = self.answer_approval(params);
                    }
                    method::METHOD_QUESTION_ANSWER => {
                        let _ = self.answer_question(params);
                    }
                    _ => {}
                }
                return;
            }
            Frame::Response { .. } => return,
        };
        if matches!(
            method.as_str(),
            method::METHOD_PROVIDERS_MODELS
                | method::METHOD_MCP_OAUTH_START
                | method::METHOD_MCP_OAUTH_COMPLETE
                | method::METHOD_MCP_OAUTH_CANCEL
        ) {
            self.query(id, method, params);
            return;
        }
        let answer = match method.as_str() {
            method::METHOD_REVIEW_START => self.review_start(id.clone(), params),
            method::METHOD_REVIEW_CANCEL => self.review_cancel(id.clone(), params),
            method::METHOD_FS_DIFF => self.workspace_diff(id.clone(), params),
            method::METHOD_BACKGROUND_CONTROL => self.control_task(id.clone(), params),
            method::METHOD_BACKGROUND_STOP_TERMINALS => self.stop_terminals(id.clone(), params),
            method::METHOD_SESSION_SHELL => self.shell(id.clone(), params),
            method::METHOD_SESSION_COMPACT => self.compact(id.clone(), params),
            _ => {
                let answer = self.call(&method, params).await;
                self.respond(id, answer);
                return;
            }
        };
        if let Err(error) = answer {
            self.respond(id, Err(error));
        }
    }

    fn respond(
        &self,
        id: hanafubuki_agent_app_server_protocol::RequestId,
        answer: Result<Value, RpcError>,
    ) {
        let frame = match answer {
            Ok(result) => Frame::response(id, result),
            Err(error) => Frame::error(id, error),
        };
        if let Some(outbound) = &self.outbound {
            let _ = outbound.send(frame);
        }
    }

    async fn call(&mut self, method: &str, params: Option<Value>) -> Result<Value, RpcError> {
        let _admission = match (&self.shutdown, method) {
            (Some(shutdown), method::METHOD_SESSION_CREATE | method::METHOD_SESSION_PROMPT) => {
                Some(
                    shutdown
                        .admit()
                        .ok_or_else(|| RpcError::internal("the server is draining"))?,
                )
            }
            _ => None,
        };
        match method {
            method::METHOD_INITIALIZE => self.initialize(params),
            method::METHOD_SESSION_IMAGE_CHUNK => {
                let chunk: hanafubuki_agent_app_server_protocol::images::ImageChunk =
                    decode(params)?;
                let session = self.known(chunk.session_id)?;
                to_value(self.uploads.append(&self.agent, session, chunk)?)
            }
            method::METHOD_SESSION_CREATE => self.create_session(params).await,
            method::METHOD_SESSION_PROMPT => self.prompt(params).await,
            method::METHOD_SESSION_STEER => self.steer(params).await,
            method::METHOD_SESSION_CANCEL => self.cancel(params).await,
            method::METHOD_SESSION_RESUME => self.resume(params),
            method::METHOD_SESSION_EVENTS => self.events(params),
            method::METHOD_SESSION_SNAPSHOT => self.session_snapshot(params),
            method::METHOD_SESSION_SET_MODEL => self.set_model(params).await,
            method::METHOD_SESSION_SET_MODE => self.set_mode(params),
            method::METHOD_SESSION_SET_ROLE => self.set_role(params).await,
            method::METHOD_SESSION_SET_EFFORT => self.set_effort(params).await,
            method::METHOD_SESSION_SET_PERMISSION_MODE => self.set_permission_mode(params),
            method::METHOD_SESSION_SET_SANDBOX_MODE => self.set_sandbox_mode(params),
            method::METHOD_SESSION_PERMISSION_MODES => self.permission_modes(params).await,
            method::METHOD_PERMISSIONS_APPROVE => self.approve_denial(params),
            method::METHOD_MODEL_FORGET => {
                let params: hanafubuki_agent_app_server_protocol::payload::ModelForgetParams =
                    decode(params)?;
                to_value(
                    self.agent
                        .forget_learned_model_facts(&params.provider_id, params.model.as_deref())
                        .await
                        .map_err(RpcError::internal)?,
                )
            }
            method::METHOD_PROVIDERS_REGISTRY => self.providers_registry().await,
            method::METHOD_MODEL_METADATA => self.model_metadata(params).await,
            method::METHOD_ROLES_LIST => self.roles(),
            method::METHOD_BACKGROUND_TASK_VIEW => self.task_view(params).await,
            method::METHOD_BACKGROUND_TERMINALS => self.terminals(params),
            method::METHOD_BACKGROUND_TASKS => self.background_tasks(params).await,
            method::METHOD_ADVISOR_STATUS => self.advisor_status(params),
            method::METHOD_ADVISOR_STATS => self.advisor_stats().await,
            method::METHOD_MEMORY_STATUS => self.memory_status(),
            method::METHOD_MEMORY_CONTRIBUTION => self.memory_contribution(params),
            method::METHOD_MEMORY_SET_CONTRIBUTION => self.memory_set_contribution(params),
            method::METHOD_MEMORY_RESET => self.memory_reset(params),
            method::METHOD_SESSION_LIST => self.list(params),
            method::METHOD_SESSION_FORK => self.fork(params),
            method::METHOD_SESSION_ARCHIVE => self.archive(params),
            method::METHOD_SESSION_RESTORE => self.restore(params),
            method::METHOD_SESSION_DELETE => self.delete(params),
            method::METHOD_SESSION_WORKING_DIRECTORY_GET => self.working_directory(params),
            method::METHOD_SESSION_WORKING_DIRECTORY_SET => self.set_working_directory(params),
            method::METHOD_APPROVAL_ANSWER => self.answer_approval(params),
            method::METHOD_QUESTION_ANSWER => self.answer_question(params),
            method::METHOD_SHUTDOWN => self.shutdown(),
            method::METHOD_PLUGINS_STATUS => self.plugins_status(),
            method::METHOD_SKILLS_LIST => self.skills_list(params),
            method::METHOD_MCP_SNAPSHOT => self.mcp_snapshot().await,
            method::METHOD_PACKAGES_STATUS => self.packages_status().await,
            method::METHOD_PACKAGES_GRANT_PERMISSIONS => self.packages_grant(params).await,
            method::METHOD_PACKAGES_SET_SETTINGS => self.packages_settings(params).await,
            method::METHOD_GOAL_GET => self.goal_get(params).await,
            method::METHOD_HOOKS_LIST => self.hooks_list().await,
            method::METHOD_REVIEW_TARGETS => self.review_targets(params).await,
            method::METHOD_WORKTREE_CREATE => self.worktree_create(params).await,
            method::METHOD_FS_ROOTS => self.fs_roots(params),
            method::METHOD_HISTORY_PRESENTED_PAGE => self.presented_page(params),
            method::METHOD_HISTORY_TOOL_DISPLAY => self.tool_display(params),
            method::METHOD_HISTORY_TRANSCRIPT => self.history_transcript(params),
            method::METHOD_HISTORY_RECENT_MESSAGES => self.history_recent_messages(params),
            method::METHOD_SESSION_RENAME => self.session_rename(params),
            method::METHOD_SESSION_EDIT_FROM_TURN => self.session_edit_from_turn(params),
            method::METHOD_TUI_PREFERENCES => to_value(
                self.agent
                    .tui_preferences()
                    .await
                    .map_err(RpcError::internal)?,
            ),
            method::METHOD_TUI_PATCH => to_value(
                self.agent
                    .write_tui_preferences(decode(params)?)
                    .await
                    .map_err(RpcError::internal)?,
            ),
            method::METHOD_SETTINGS_CATALOG => self.settings_catalog().await,
            method::METHOD_SETTINGS_VIEW => self.settings_view().await,
            method::METHOD_SETTINGS_WRITE => self.settings_write(params).await,
            method::METHOD_SETTINGS_ACTION => self.settings_action(params).await,
            method::METHOD_FS_READ => self.fs_read(params),
            method::METHOD_FS_LIST => self.fs_list(params),
            method::METHOD_FS_LIST_DIRECTORIES => self.fs_list_directories(params),
            method::METHOD_FS_WATCH => self.fs_watch(params),
            method::METHOD_FS_UNWATCH => self.fs_unwatch(params),
            method::METHOD_WORKTREE_BIND => self.worktree_bind(params).await,
            method::METHOD_GOAL_SET => self.goal_set(params).await,
            method::METHOD_GOAL_CLEAR => self.goal_clear(params).await,
            method::METHOD_GOAL_PAUSE => self.goal_pause(params).await,
            method::METHOD_GOAL_RESUME => self.goal_resume(params).await,
            other => Err(RpcError::method_not_found(other)),
        }
    }

    fn initialize(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: InitializeParams = decode(params)?;
        if params.protocol_version != PROTOCOL_VERSION {
            return Err(RpcError::incompatible_version(
                PROTOCOL_VERSION,
                Some(params.protocol_version),
            ));
        }
        self.capabilities = params.capabilities;
        to_value(InitializeResult {
            server_info: self.options.server.clone(),
            protocol_version: PROTOCOL_VERSION,
        })
    }

    async fn create_session(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: SessionCreateParams = decode(params)?;
        let mode = match params.mode.as_deref() {
            None | Some("default") => AgentSessionMode::Default,
            Some("plan") => AgentSessionMode::Plan,
            Some(other) => {
                return Err(RpcError::invalid_params(
                    "mode",
                    format!("`{other}` is neither `default` nor `plan`"),
                ))
            }
        };
        let snapshot = self
            .agent
            .create_session(mode, params.role)
            .await
            .map_err(RpcError::internal)?;
        self.hold(snapshot.id);
        to_value(SessionCreateResult {
            session_id: snapshot.id.value(),
            mode: mode_name(snapshot.mode).to_string(),
            role: snapshot.role,
        })
    }

    /// The session as this Agent has it: what a client reads after creating
    /// one, to fill a header without guessing.
    fn session_snapshot(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: SessionIdParams = decode(params)?;
        let session_id = self.known(params.session_id)?;
        let snapshot = self
            .agent
            .snapshot(session_id)
            .map_err(|error| RpcError::internal(error.to_string()))?;
        to_value(snapshot)
    }

    /// Switches the session to `model` on its own Provider, as `/model` does
    /// on this machine, and answers with the session as it now is.
    async fn set_model(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: SessionSetModelParams = decode(params)?;
        let session_id = self.known(params.session_id)?;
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
    fn set_mode(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: SessionSetModeParams = decode(params)?;
        let session_id = self.known(params.session_id)?;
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
    async fn set_role(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: SessionSetRoleParams = decode(params)?;
        let session_id = self.known(params.session_id)?;
        let snapshot = self
            .agent
            .set_session_role(session_id, &params.role)
            .await
            .map_err(|error| RpcError::internal(error.to_string()))?;
        to_value(snapshot)
    }

    /// Sets the session's reasoning effort, as `/effort` does on this machine.
    async fn set_effort(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: SessionSetEffortParams = decode(params)?;
        let session_id = self.known(params.session_id)?;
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
    fn set_permission_mode(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: SessionSetPermissionModeParams = decode(params)?;
        let session_id = self.known(params.session_id)?;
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
    fn set_sandbox_mode(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: SessionSetSandboxModeParams = decode(params)?;
        let session_id = self.known(params.session_id)?;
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
    async fn permission_modes(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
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
    fn approve_denial(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: PermissionsApproveParams = decode(params)?;
        let session_id = self.known(params.session_id)?;
        self.agent
            .approve_denied_action(session_id, &params.review_id)
            .map_err(|error| RpcError::internal(error.to_string()))?;
        Ok(Value::Object(serde_json::Map::new()))
    }

    fn answer_approval(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
        let answer: ApprovalAnswer = decode(params)?;
        let decision = match answer.decision {
            ApprovalDecision::AllowOnce => ApprovalUserDecision::AllowOnce,
            ApprovalDecision::AllowForSession => ApprovalUserDecision::AllowForSession,
            ApprovalDecision::Deny => ApprovalUserDecision::Deny,
        };
        let session_id = self.interaction_session(answer.session_id)?;
        self.agent
            .resolve_approval(
                session_id,
                parse_turn(&answer.turn_id)?,
                parse_generation(answer.generation)?,
                parse_request(&answer.request_id)?,
                decision,
            )
            .map_err(|error| RpcError::internal(error.to_string()))?;
        Ok(Value::Object(serde_json::Map::new()))
    }

    fn answer_question(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
        self.settle_question(params)
    }

    fn shutdown(&mut self) -> Result<Value, RpcError> {
        self.stop = true;
        // A process that serves many connections has to be told as a whole
        // that it is ending: `stop` alone ends this connection, and the next
        // one would be served as if nothing happened.
        if let Some(signal) = self.shutdown.as_ref() {
            signal.notify();
        }
        Ok(Value::Object(serde_json::Map::new()))
    }

    /// Where a turn's events go. A turn is only started once a carrier is
    /// serving, so the sender is there; the fallback keeps the type total.
    fn sink(&self) -> Arc<EventForwarder> {
        EventForwarder::new(self.routes.clone(), self.agent.clone())
    }

    fn interaction_session(&self, session_id: u64) -> Result<AgentSessionId, RpcError> {
        if self
            .routes
            .interaction_route(session_id)
            .is_some_and(|(_, owner)| owner == self.connection)
        {
            return Ok(AgentSessionId::new(session_id));
        }
        Err(RpcError::invalid_params(
            "sessionId",
            "this connection does not control the interaction",
        ))
    }

    fn known(&self, session_id: u64) -> Result<AgentSessionId, RpcError> {
        if !self
            .routes
            .route(session_id)
            .is_some_and(|(_, owner)| owner == self.connection)
        {
            return Err(RpcError::invalid_params(
                "sessionId",
                format!("this connection does not drive session {session_id}"),
            ));
        }
        Ok(AgentSessionId::new(session_id))
    }

    /// Takes `session_id` on this connection: it is this connection's to
    /// drive, and its events go here from now on.
    fn hold(&mut self, session_id: AgentSessionId) {
        if let Some(outbound) = &self.outbound {
            self.routes.hold(
                session_id.value(),
                self.connection,
                outbound.clone(),
                self.capabilities.clone(),
            );
        }
    }

    fn status(&self, session_id: u64, status: SessionStatus) {
        let Some(outbound) = &self.outbound else {
            return;
        };
        if let Ok(params) = serde_json::to_value(SessionStatusParams { session_id, status }) {
            let _ = outbound.send(Frame::notification(
                method::METHOD_SESSION_STATUS,
                Some(params),
            ));
        }
    }
}

fn decode<T: DeserializeOwned>(params: Option<Value>) -> Result<T, RpcError> {
    serde_json::from_value(params.unwrap_or(Value::Null))
        .map_err(|error| RpcError::invalid_params("params", error.to_string()))
}

fn to_value<T: serde::Serialize>(value: T) -> Result<Value, RpcError> {
    serde_json::to_value(value).map_err(|error| RpcError::internal(error.to_string()))
}

fn mode_name(mode: AgentSessionMode) -> &'static str {
    match mode {
        AgentSessionMode::Default => "default",
        AgentSessionMode::Plan => "plan",
    }
}

/// The turn a receipt named. A client sends back an id this server gave it,
/// so a value that does not parse is the client's mistake, not a bug here.
fn parse_turn(text: &str) -> Result<AgentTurnId, RpcError> {
    text.parse::<u64>()
        .map(AgentTurnId::new)
        .map_err(|_| RpcError::invalid_params("turnId", format!("`{text}` is not a turn id")))
}

fn parse_generation(generation: u64) -> Result<hanafubuki_agent::AgentGeneration, RpcError> {
    Ok(hanafubuki_agent::AgentGeneration::new(generation))
}

/// A question's id, which the kernel numbers.
fn parse_user_input(text: &str) -> Result<hanafubuki_agent::AgentUserInputRequestId, RpcError> {
    text.parse::<u64>()
        .map(hanafubuki_agent::AgentUserInputRequestId::new)
        .map_err(|_| {
            RpcError::invalid_params("requestId", format!("`{text}` is not a question id"))
        })
}

fn parse_request(text: &str) -> Result<ApprovalRequestId, RpcError> {
    text.parse::<u64>()
        .map(ApprovalRequestId::from_number)
        .map_err(|_| RpcError::invalid_params("requestId", format!("`{text}` is not a request id")))
}
