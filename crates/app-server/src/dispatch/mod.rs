//! The server: the calls a client makes, and the answers it gets.
//!
//! One loop reads the carrier's frames and dispatches each. Approvals and
//! questions travel the other way: a turn that needs one sends a request and
//! the loop keeps reading, so the client's answer arrives while the turn
//! waits rather than after it.

mod manage;
mod sessions;

use std::sync::Arc;

use hanafubuki_agent::{
    AgentApplicationService, AgentEventSink, AgentSessionId, AgentSessionMode, AgentTurnId,
    AgentTurnRequest, ApprovalRequestId, ApprovalUserDecision,
};
use hanafubuki_agent_app_server_protocol::error::{RpcError, PROTOCOL_VERSION};
use hanafubuki_agent_app_server_protocol::frame::Frame;
use hanafubuki_agent_app_server_protocol::method;
use hanafubuki_agent_app_server_protocol::payload::{
    ApprovalAnswer, ApprovalDecision, ClientCapabilities, ContentBlock, EditFromTurnParams,
    FsEntry, FsListParams, FsListResult, FsReadParams, FsReadResult, FsRootsParams, FsRootsResult,
    GoalSetParams, InitializeParams, InitializeResult, PermissionsApproveParams, QuestionAnswer,
    RecentMessagesParams, ServerInfo, SessionCreateParams, SessionCreateResult,
    SessionEventsParams, SessionForkParams, SessionForkResult, SessionIdParams, SessionListParams,
    SessionListSkillsParams, SessionPermissionModesResult, SessionPromptParams,
    SessionPromptResult, SessionResumeParams, SessionResumeResult, SessionSetEffortParams,
    SessionSetModeParams, SessionSetModelParams, SessionSetPermissionModeParams,
    SessionSetRoleParams, SessionSetSandboxModeParams, SessionStatus, SessionStatusParams,
    SessionSteerParams, SessionSteerResult, SessionWorkingDirectorySetParams, WorktreeBindParams,
    WorktreeCreateParams,
};
use parking_lot::Mutex;
use serde::de::DeserializeOwned;
use serde_json::Value;
use tokio::sync::mpsc::UnboundedSender;

use crate::approval::Pending;
use crate::registry::Sessions;
use crate::sink::EventForwarder;

/// What the server reports about itself at `initialize`.
pub struct AppServerOptions {
    pub server: ServerInfo,
}

/// The server over one connection.
pub struct AppServer {
    agent: Arc<AgentApplicationService>,
    options: AppServerOptions,
    sessions: Arc<Sessions>,
    pending: Arc<Pending>,
    capabilities: Arc<Mutex<ClientCapabilities>>,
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
            sessions: Arc::new(Sessions::new()),
            pending: Arc::new(Pending::new()),
            capabilities: Arc::new(Mutex::new(ClientCapabilities::default())),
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
        let Frame::Request {
            id, method, params, ..
        } = frame
        else {
            // A notification is not answered; a response is not expected
            // here, since every request travels one way or the other as a
            // call the far side answers.
            return;
        };
        let answer = self.call(&method, params).await;
        let frame = match answer {
            Ok(result) => Frame::response(id, result),
            Err(error) => Frame::error(id, error),
        };
        if let Some(outbound) = &self.outbound {
            let _ = outbound.send(frame);
        }
    }

    async fn call(&mut self, method: &str, params: Option<Value>) -> Result<Value, RpcError> {
        match method {
            method::METHOD_INITIALIZE => self.initialize(params),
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
            method::METHOD_PROVIDERS_REGISTRY => self.providers_registry().await,
            method::METHOD_MODEL_METADATA => self.model_metadata(params).await,
            method::METHOD_ROLES_LIST => self.roles(),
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
            method::METHOD_REVIEW_TARGETS => self.review_targets().await,
            method::METHOD_REVIEW_START => self.review_start(params).await,
            method::METHOD_WORKTREE_CREATE => self.worktree_create(params).await,
            method::METHOD_FS_ROOTS => self.fs_roots(params),
            method::METHOD_HISTORY_TRANSCRIPT => self.history_transcript(params),
            method::METHOD_HISTORY_RECENT_MESSAGES => self.history_recent_messages(params),
            method::METHOD_SESSION_RENAME => self.session_rename(params),
            method::METHOD_SESSION_EDIT_FROM_TURN => self.session_edit_from_turn(params),
            method::METHOD_SETTINGS_CATALOG => self.settings_catalog().await,
            method::METHOD_SETTINGS_VIEW => self.settings_view().await,
            method::METHOD_SETTINGS_WRITE => self.settings_write(params).await,
            method::METHOD_SETTINGS_ACTION => self.settings_action(params).await,
            method::METHOD_FS_READ => self.fs_read(params),
            method::METHOD_FS_LIST => self.fs_list(params),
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
        *self.capabilities.lock() = params.capabilities;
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

    async fn prompt(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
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
        self.sessions.started(&accepted);
        self.status(params.session_id, SessionStatus::Running);
        to_value(SessionPromptResult {
            turn_id: accepted.turn_id.to_string(),
            generation: accepted.generation.value(),
        })
    }

    async fn steer(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: SessionSteerParams = decode(params)?;
        let session_id = self.known(params.session_id)?;
        let turn = self.sessions.running(params.session_id).ok_or_else(|| {
            RpcError::invalid_params("sessionId", "the session runs no turn to steer")
        })?;
        let sink = self.sink();
        // `Ok` is the acceptance: a steering the turn would not take is an
        // error, so reaching here means it was queued.
        let accepted = self
            .agent
            .steer_turn_with_sink(
                session_id,
                parse_turn(&turn.turn_id)?,
                parse_generation(turn.generation)?,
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

    async fn cancel(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: SessionIdParams = decode(params)?;
        let session_id = self.known(params.session_id)?;
        let turn = self.sessions.running(params.session_id).ok_or_else(|| {
            RpcError::invalid_params("sessionId", "the session runs no turn to cancel")
        })?;
        self.agent
            .cancel_turn(
                session_id,
                parse_turn(&turn.turn_id)?,
                parse_generation(turn.generation)?,
            )
            .await
            .map_err(|error| RpcError::internal(error.to_string()))?;
        self.pending.clear();
        self.sessions.idle(params.session_id);
        self.status(params.session_id, SessionStatus::Idle);
        Ok(Value::Object(serde_json::Map::new()))
    }

    fn resume(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: SessionResumeParams = decode(params)?;
        let session_id = AgentSessionId::new(params.session_id);
        // A session this process does not have is the client's mistake, not a
        // server failure: it names an id, and no such session is there.
        let snapshot = self.agent.snapshot(session_id).map_err(|error| {
            RpcError::invalid_params(
                "sessionId",
                format!("no session {} to resume: {error}", params.session_id),
            )
        })?;
        self.hold(session_id);
        // What the client missed, so taking a session over and catching up is
        // one call rather than three.
        let after = params
            .from_sequence
            .map(hanafubuki_agent::AgentEventSequence::new);
        let batch = self
            .agent
            .events_since(session_id, after)
            .map_err(|error| RpcError::internal(error.to_string()))?;
        let events = batch
            .events
            .into_iter()
            .map(|event| serde_json::to_value(event).unwrap_or(Value::Null))
            .collect();
        to_value(SessionResumeResult {
            snapshot: serde_json::to_value(snapshot).unwrap_or(Value::Null),
            events,
            next_sequence: batch.next_sequence.value(),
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
        let current = self
            .agent
            .snapshot(session_id)
            .map_err(|error| RpcError::internal(error.to_string()))?;
        let snapshot = self
            .agent
            .set_session_model(hanafubuki_agent::AgentSessionModelSelectionRequest {
                session_id,
                generation: current.generation,
                revision: current.revision,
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
        let session_id = self.known(answer.session_id)?;
        self.agent
            .resolve_approval(
                session_id,
                parse_turn(&answer.turn_id)?,
                parse_generation(answer.generation)?,
                parse_request(&answer.request_id)?,
                decision,
            )
            .map_err(|error| RpcError::internal(error.to_string()))?;
        self.pending
            .answer_approval(&answer.request_id, answer.decision);
        Ok(Value::Object(serde_json::Map::new()))
    }

    fn answer_question(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
        let answer: QuestionAnswer = decode(params)?;
        if !self.pending.answer_question(&answer) {
            return Err(RpcError::invalid_params(
                "requestId",
                "no question of that id waits for an answer",
            ));
        }
        Ok(Value::Object(serde_json::Map::new()))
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
    fn sink(&self) -> Arc<dyn AgentEventSink> {
        EventForwarder::new(
            self.routes.clone(),
            self.sessions.clone(),
            self.pending.clone(),
            self.capabilities.clone(),
            self.agent.clone(),
        )
    }

    fn known(&self, session_id: u64) -> Result<AgentSessionId, RpcError> {
        if !self.sessions.contains(session_id) {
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
        self.sessions.insert(session_id);
        if let Some(outbound) = &self.outbound {
            self.routes
                .hold(session_id.value(), self.connection, outbound.clone());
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

fn parse_request(text: &str) -> Result<ApprovalRequestId, RpcError> {
    serde_json::from_value(serde_json::Value::String(text.to_string()))
        .map_err(|_| RpcError::invalid_params("requestId", format!("`{text}` is not a request id")))
}
