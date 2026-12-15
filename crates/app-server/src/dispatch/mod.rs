//! The server: the calls a client makes, and the answers it gets.
//!
//! One loop reads the carrier's frames and dispatches each. Approvals and
//! questions travel the other way: a turn that needs one sends a request and
//! the loop keeps reading, so the client's answer arrives while the turn
//! waits rather than after it.

mod authorization;
mod background;
mod extensions;
mod images;
mod inputs;
mod manage;
mod mention_search;
mod queries;
mod session_settings;
mod sessions;
mod settings;
mod side;
mod trajectory;
mod transcript;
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
    maintenance: Option<crate::ServerMaintenance>,
    agent: Arc<AgentApplicationService>,
    options: AppServerOptions,
    management: bool,
    instance_id: Option<String>,
    startup_options: std::collections::BTreeMap<String, String>,
    uploads: images::Uploads,
    extension_calls: hanafubuki_agent::AgentCancellationToken,
    mention_searches: std::collections::BTreeMap<
        u64,
        (
            Option<AgentSessionId>,
            hanafubuki_agent::mention_search::FileSearchSession,
        ),
    >,
    capabilities: ClientCapabilities,
    trajectory_enabled: bool,
    /// The carrier's sender, set when the connection is served: frames must
    /// leave by the carrier, so the server does not take one before it.
    outbound: Option<UnboundedSender<Frame>>,
    /// Set once the client asks the server to stop.
    stop: Option<crate::shutdown::Stop>,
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
            maintenance: None,
            management: true,
            instance_id: None,
            startup_options: Default::default(),
            uploads: Default::default(),
            extension_calls: Default::default(),
            mention_searches: Default::default(),
            capabilities: ClientCapabilities::default(),
            trajectory_enabled: false,
            outbound: None,
            stop: None,
            shutdown,
            watches: std::collections::BTreeMap::new(),
            routes,
            connection,
        }
    }

    pub fn with_startup_options(
        mut self,
        options: std::collections::BTreeMap<String, String>,
    ) -> Self {
        self.startup_options = options;
        self
    }
    pub fn with_maintenance(mut self, handler: crate::ServerMaintenance) -> Self {
        self.maintenance = Some(handler);
        self
    }

    pub fn with_instance_id(mut self, id: String) -> Self {
        self.instance_id = Some(id);
        self
    }

    /// Serves one connection until its carrier stops, the client asks the
    /// server to shut down, or the carrier itself fails.
    pub async fn serve(&mut self, carrier: crate::transport::Carrier) -> Result<(), String> {
        let crate::transport::Carrier {
            management,
            mut inbound,
            outbound,
            running,
        } = carrier;
        self.management = management;
        self.outbound = Some(outbound);
        // The carrier's own work writes the frames this loop queues, and
        // reads the ones it hands over; it runs beside the loop for as long
        // as the connection lasts.
        let carrier_task = tokio::spawn(running);
        let mut extensions = self.agent.subscribe_extensions();
        let mut plugins = self.agent.subscribe_plugins();
        loop {
            tokio::select! {
                frame = inbound.recv() => {
                    let Some(frame) = frame else { break };
                    self.handle(frame).await;
                }
                Ok(()) = plugins.changed(), if self.capabilities.trajectory => {
                    self.notify_trajectory_change();
                }
                Ok(()) = extensions.changed(), if self.management && self.capabilities.extensions => {
                    if let Some(outbound) = &self.outbound {
                        let _ = outbound.send(Frame::notification(method::METHOD_EXTENSIONS_CHANGED,Some(serde_json::json!({}))));
                    }
                }
            }
            if self.stop.is_some() {
                break;
            }
        }
        self.extension_calls.cancel();
        if let Some(stop) = self.stop {
            if let Some(outbound) = &self.outbound {
                let _ = outbound.send(Frame::notification(method::METHOD_SERVER_SHUTDOWN, None));
            }
            let _ = carrier_task.await;
            if let Some(signal) = &self.shutdown {
                signal.request(stop);
            }
        } else {
            carrier_task.abort();
        }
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
        if !self.management && authorization::requires_management(&method) {
            self.respond(
                id,
                Err(RpcError::new(
                    hanafubuki_agent_app_server_protocol::error::NOT_AUTHORIZED,
                    "this operation requires an authenticated management connection",
                )),
            );
            return;
        }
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
            method::METHOD_ADVISOR_CONSULT
            | method::METHOD_ADVISOR_ACTIVE
            | method::METHOD_SESSION_THREAD_PROGRESS
            | method::METHOD_SESSION_THREAD_SEARCH
            | method::METHOD_SESSION_TITLE_SUGGEST => {
                self.session_feature(id.clone(), &method, params)
            }
            method::METHOD_SESSION_TRAJECTORY_PAGE | method::METHOD_SESSION_TRAJECTORY_DETAIL => {
                self.trajectory(id.clone(), &method, params)
            }
            method::METHOD_EXTENSIONS_INVOKE => self.invoke_extension(id.clone(), params),
            method::METHOD_MANAGEMENT_APPLY => self.apply_management(id.clone(), params),
            method::METHOD_MAINTENANCE => self.maintenance(id.clone(), params),
            method::METHOD_REVIEW_START => self.review_start(id.clone(), params),
            method::METHOD_REVIEW_CANCEL => self.review_cancel(id.clone(), params),
            method::METHOD_FS_DIFF => self.workspace_diff(id.clone(), params),
            method::METHOD_BACKGROUND_CONTROL => self.control_task(id.clone(), params),
            method::METHOD_BACKGROUND_STOP_TERMINALS => self.stop_terminals(id.clone(), params),
            method::METHOD_INPUT_SUBMIT => self.submit_input(id.clone(), params),
            method::METHOD_SESSION_SHELL => self.shell(id.clone(), params),
            method::METHOD_SIDE_CLOSE => self.side_close(id.clone(), params),
            method::METHOD_SESSION_RECAP => self.recap(id.clone(), params),
            method::METHOD_SESSION_EXPORT_FILE => self.export_file(id.clone(), params),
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
            (
                Some(shutdown),
                method::METHOD_SESSION_CREATE
                | method::METHOD_SESSION_PROMPT
                | method::METHOD_SESSION_IMPLEMENT_PLAN
                | method::METHOD_SIDE_CREATE,
            ) => Some(
                shutdown
                    .admit()
                    .ok_or_else(|| RpcError::internal("the server is draining"))?,
            ),
            _ => None,
        };
        match method {
            method::METHOD_INITIALIZE => self.initialize(params),
            method::METHOD_EXTENSIONS_LIST => self.list_extensions(params).await,
            method::METHOD_SESSION_IMAGE_PREVIEW => self.image_preview(params),
            method::METHOD_SESSION_IMAGE_CHUNK => self.image_chunk(params),
            method::METHOD_SESSION_EXPORT
            | method::METHOD_SESSION_EXPORT_PATH
            | method::METHOD_SESSION_LAST_ANSWER
            | method::METHOD_SESSION_CONTEXT
            | method::METHOD_SESSION_COMPRESSION => {
                self.read_transcript_command(method, params).await
            }
            method::METHOD_SIDE_CREATE => self.side_create(params),
            method::METHOD_SIDE_LIST => self.side_list(params),
            method::METHOD_SIDE_PROMPT => self.side_prompt(params),
            method::METHOD_SESSION_CREATE => self.create_session(params).await,
            method::METHOD_INPUT_LIST => self.input_receipts(params),
            method::METHOD_INPUT_RELEASE => self.release_input(params),
            method::METHOD_SESSION_IMPLEMENT_PLAN => self.implement_plan(params).await,
            method::METHOD_SESSION_PROMPT => self.prompt(params).await,
            method::METHOD_SESSION_STEER => self.steer(params).await,
            method::METHOD_SESSION_CANCEL => self.cancel(params).await,
            method::METHOD_SESSION_RESUME => self.resume(params),
            method::METHOD_SESSION_EVENTS => self.events(params),
            method::METHOD_SESSION_INSTRUCTIONS => self.set_instructions_file(params),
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
            method::METHOD_BACKGROUND_TERMINAL_OUTPUT => self.terminal_output(params),
            method::METHOD_BACKGROUND_TERMINALS => self.terminals(params),
            method::METHOD_BACKGROUND_TASKS => self.background_tasks(params).await,
            method::METHOD_ADVISOR_STATUS => self.advisor_status(params),
            method::METHOD_ADVISOR_STATS => self.advisor_stats().await,
            method::METHOD_MEMORY_STATUS => self.memory_status(),
            method::METHOD_MEMORY_CONTRIBUTION => self.memory_contribution(params),
            method::METHOD_MEMORY_SET_CONTRIBUTION => self.memory_set_contribution(params),
            method::METHOD_MEMORY_RESET => self.memory_reset(params),
            method::METHOD_SESSION_STATUS_VIEW => {
                let p: SessionIdParams = decode(params)?;
                let id = self.interaction_session(p.session_id)?;
                to_value(
                    self.agent
                        .session_status_view(id)
                        .map_err(|e| RpcError::internal(e.to_string()))?,
                )
            }
            method::METHOD_SESSION_LIVE => to_value(self.agent.live_session_summaries()),
            method::METHOD_SESSION_LIST => self.list(params),
            method::METHOD_SESSION_FORK => self.fork(params),
            method::METHOD_SESSION_ARCHIVE => self.archive(params),
            method::METHOD_SESSION_RESTORE => self.restore(params),
            method::METHOD_SESSION_DELETE => self.delete(params),
            method::METHOD_SESSION_WORKING_DIRECTORY_GET => self.working_directory(params),
            method::METHOD_SESSION_WORKING_DIRECTORY_SET => self.set_working_directory(params),
            method::METHOD_APPROVAL_ANSWER => self.answer_approval(params),
            method::METHOD_QUESTION_ANSWER => self.answer_question(params),
            method::METHOD_SHUTDOWN | method::METHOD_DAEMON_FORCE_SHUTDOWN => self.shutdown(method),
            method::METHOD_PLUGINS_STATUS => self.plugins_status(),
            method::METHOD_SKILLS_LIST => self.skills_list(params),
            method::METHOD_MCP_SNAPSHOT => self.mcp_snapshot().await,
            method::METHOD_PACKAGES_STATUS => self.packages_status().await,
            method::METHOD_PACKAGES_GRANT_PERMISSIONS => self.packages_grant(params).await,
            method::METHOD_PACKAGES_SET_SETTINGS => self.packages_settings(params).await,
            method::METHOD_GOAL_GET => self.goal_get(params).await,
            method::METHOD_HOOKS_LIST => self.hooks_list().await,
            method::METHOD_REVIEW_TARGETS => self.review_targets(params).await,
            method::METHOD_WORKTREE_AVAILABILITY => self.worktree_availability(params).await,
            method::METHOD_WORKTREE_LIST => self.worktree_list(params).await,
            method::METHOD_WORKTREE_REMOVE => self.worktree_remove(params).await,
            method::METHOD_WORKTREE_CREATE => self.worktree_create(params).await,
            method::METHOD_MENTION_SEARCH => self.mention_search(params),
            method::METHOD_FS_ROOTS => self.fs_roots(params),
            method::METHOD_INTERFACE_THEMES => {
                to_value(self.agent.interface_themes().map_err(RpcError::internal)?)
            }
            method::METHOD_INTERFACE_STATE => to_value(self.agent.interface_state()),
            method::METHOD_INTERFACE_PATCH => {
                let patch = decode(params)?;
                self.agent
                    .patch_interface_state(patch)
                    .map_err(RpcError::internal)?;
                to_value(())
            }
            method::METHOD_HISTORY_FILE_REFERENCES => self.file_references(params),
            method::METHOD_HISTORY_PRESENTED_PAGE => self.presented_page(params),
            method::METHOD_HISTORY_TOOL_DISPLAY => self.tool_display(params),
            method::METHOD_HISTORY_OPEN => {
                let p: hanafubuki_agent_app_server_protocol::payload::HistoryOpenParams =
                    decode(params)?;
                let opened = self
                    .agent
                    .open_session(AgentSessionId::new(p.session_id), p.page_size)
                    .map_err(|e| RpcError::internal(e.to_string()))?;
                to_value(opened)
            }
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
            method::METHOD_DIAGNOSTICS_WARNINGS => {
                let p: hanafubuki_agent_app_server_protocol::payload::WarningsParams =
                    decode(params)?;
                to_value(if p.configuration_only {
                    self.agent.config_warnings()
                } else {
                    self.agent.warnings().await
                })
            }
            method::METHOD_SETTINGS_SECRET => self.settings_secret(params).await,
            method::METHOD_SETTINGS_VIEW => self.settings_view().await,
            method::METHOD_SETTINGS_WRITE => self.settings_write(params).await,
            method::METHOD_SETTINGS_ACTION => self.settings_action(params).await,
            method::METHOD_FS_READ => self.fs_read(params),
            method::METHOD_FS_DOCUMENT_LINK => {
                let p: hanafubuki_agent_app_server_protocol::filesystem::DocumentLinkParams =
                    decode(params)?;
                let session = p.session_id.map(|id| self.known(id)).transpose()?;
                let path = self
                    .agent
                    .resolve_document_link(
                        session,
                        std::path::Path::new(&p.document),
                        std::path::Path::new(&p.link),
                    )
                    .map_err(RpcError::internal)?;
                to_value(path)
            }
            method::METHOD_FS_LIST => self.fs_list(params),
            method::METHOD_FS_RESOLVE_DIRECTORY => {
                let p: hanafubuki_agent_app_server_protocol::filesystem::ResolveDirectoryParams =
                    decode(params)?;
                let path = self
                    .agent
                    .resolve_working_directory(
                        p.base.as_deref().map(std::path::Path::new),
                        std::path::Path::new(&p.path),
                    )
                    .map_err(RpcError::internal)?;
                to_value(path.native_text())
            }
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
        self.trajectory_enabled = self.agent.trajectory_available();
        to_value(InitializeResult {
            trajectory: true,
            trajectory_enabled: self.trajectory_enabled,
            rich_history: self.capabilities.rich_history,
            extensions: self.management && self.capabilities.extensions,
            platform: std::env::consts::OS.into(),
            instance: self.instance_id.clone().map(|id| {
                hanafubuki_agent_app_server_protocol::payload::ServerInstance {
                    id,
                    pid: std::process::id(),
                    startup_options: self.startup_options.clone(),
                }
            }),
            server_info: self.options.server.clone(),
            protocol_version: PROTOCOL_VERSION,
        })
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

    fn shutdown(&mut self, method: &str) -> Result<Value, RpcError> {
        use crate::shutdown::Stop;
        self.stop = Some(if method == method::METHOD_SHUTDOWN {
            Stop::Graceful
        } else if self.shutdown.as_ref().is_some_and(|signal| signal.local) {
            Stop::Forced
        } else {
            return Err(RpcError::method_not_found(method));
        });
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
