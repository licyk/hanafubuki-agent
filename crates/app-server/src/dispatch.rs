//! The server: the calls a client makes, and the answers it gets.
//!
//! One loop reads the carrier's frames and dispatches each. Approvals and
//! questions travel the other way: a turn that needs one sends a request and
//! the loop keeps reading, so the client's answer arrives while the turn
//! waits rather than after it.

use std::sync::Arc;

use hanafubuki_agent::{
    AgentApplicationService, AgentEventSink, AgentSessionId, AgentSessionMode, AgentTurnId,
    AgentTurnRequest, ApprovalRequestId, ApprovalUserDecision,
};
use hanafubuki_agent_app_server_protocol::error::{RpcError, PROTOCOL_VERSION};
use hanafubuki_agent_app_server_protocol::frame::Frame;
use hanafubuki_agent_app_server_protocol::method;
use hanafubuki_agent_app_server_protocol::payload::{
    ApprovalAnswer, ApprovalDecision, ClientCapabilities, ContentBlock, InitializeParams,
    InitializeResult, QuestionAnswer, ServerInfo, SessionCreateParams, SessionCreateResult,
    SessionEventsParams, SessionForkParams, SessionForkResult, SessionIdParams, SessionListParams,
    SessionListSkillsParams, SessionPromptParams, SessionPromptResult, SessionSetEffortParams,
    SessionSetModeParams, SessionSetModelParams, SessionSetRoleParams, SessionStatus,
    SessionStatusParams, SessionSteerParams, SessionSteerResult, SessionWorkingDirectorySetParams,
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
}

impl AppServer {
    pub fn new(agent: Arc<AgentApplicationService>, options: AppServerOptions) -> Self {
        Self {
            agent,
            options,
            sessions: Arc::new(Sessions::new()),
            pending: Arc::new(Pending::new()),
            capabilities: Arc::new(Mutex::new(ClientCapabilities::default())),
            outbound: None,
            stop: false,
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
        self.sessions.insert(snapshot.id);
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
        let params: SessionIdParams = decode(params)?;
        let session_id = AgentSessionId::new(params.session_id);
        self.agent
            .snapshot(session_id)
            .map_err(|error| RpcError::internal(error.to_string()))?;
        self.sessions.insert(session_id);
        Ok(Value::Object(serde_json::Map::new()))
    }

    fn events(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: SessionEventsParams = decode(params)?;
        let session_id = self.known(params.session_id)?;
        let after = params
            .from_sequence
            .map(hanafubuki_agent::AgentEventSequence::new);
        let batch = self
            .agent
            .events_since(session_id, after)
            .map_err(|error| RpcError::internal(error.to_string()))?;
        to_value(batch)
    }

    fn working_directory(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: SessionIdParams = decode(params)?;
        let session_id = self.known(params.session_id)?;
        let summary = self
            .agent
            .session_summary(session_id)
            .map_err(|error| RpcError::internal(error.to_string()))?;
        to_value(serde_json::json!({ "cwd": summary.cwd }))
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

    fn set_working_directory(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: SessionWorkingDirectorySetParams = decode(params)?;
        let session_id = self.known(params.session_id)?;
        let snapshot = self
            .agent
            .snapshot(session_id)
            .map_err(|error| RpcError::internal(error.to_string()))?;
        self.agent
            .set_session_workspace(hanafubuki_agent::AgentSessionWorkspaceRequest {
                session_id,
                generation: snapshot.generation,
                revision: snapshot.revision,
                paths: vec![params.path],
            })
            .map_err(|error| RpcError::internal(error.to_string()))?;
        self.working_directory(Some(serde_json::json!({
            "sessionId": params.session_id
        })))
    }

    fn list(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: SessionListParams = decode(params)?;
        let lifecycle = match params.lifecycle.as_deref() {
            None | Some("available") => hanafubuki_agent::AgentSessionLifecycle::Available,
            Some("archived") => hanafubuki_agent::AgentSessionLifecycle::Archived,
            Some(other) => {
                return Err(RpcError::invalid_params(
                    "lifecycle",
                    format!("`{other}` is neither `available` nor `archived`"),
                ))
            }
        };
        let page = self
            .agent
            .list_sessions_page(hanafubuki_agent::AgentSessionListRequest {
                page_size: params.page_size.unwrap_or(50),
                cursor: params.cursor,
                lifecycle,
                search: params.search,
                cwd: params.cwd,
                ..Default::default()
            })
            .map_err(|error| RpcError::internal(error.to_string()))?;
        to_value(page)
    }

    fn fork(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: SessionForkParams = decode(params)?;
        let session_id = self.known(params.session_id)?;
        let snapshot = self
            .agent
            .snapshot(session_id)
            .map_err(|error| RpcError::internal(error.to_string()))?;
        // Forking at the head copies the whole conversation and restores no
        // prompt; forking before a turn puts that turn's prompt back.
        let (forked, restored_prompt) = if params.at_head {
            let outcome = self
                .agent
                .fork_session_at_head(hanafubuki_agent::AgentSessionHeadForkRequest {
                    source_session_id: session_id,
                    source_generation: snapshot.generation,
                    source_revision: snapshot.revision,
                })
                .map_err(RpcError::internal)?;
            (outcome.session.id, None)
        } else {
            let before_turn = params.before_turn_id.ok_or_else(|| {
                RpcError::invalid_params("beforeTurnId", "a fork not at the head names its turn")
            })?;
            let outcome = self
                .agent
                .fork_session_before_turn(hanafubuki_agent::AgentSessionForkRequest {
                    source_session_id: session_id,
                    source_generation: snapshot.generation,
                    source_revision: snapshot.revision,
                    before_turn_id: parse_turn(&before_turn)?,
                })
                .map_err(RpcError::internal)?;
            (outcome.session.id, Some(outcome.restored_prompt))
        };
        self.sessions.insert(forked);
        to_value(SessionForkResult {
            session_id: forked.value(),
            restored_prompt,
        })
    }

    fn archive(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: SessionIdParams = decode(params)?;
        let session_id = self.known(params.session_id)?;
        let snapshot = self
            .agent
            .snapshot(session_id)
            .map_err(|error| RpcError::internal(error.to_string()))?;
        self.agent
            .archive_session(session_id, snapshot.generation, snapshot.revision)
            .map_err(|error| RpcError::internal(error.to_string()))?;
        Ok(Value::Object(serde_json::Map::new()))
    }

    fn restore(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: SessionIdParams = decode(params)?;
        let session_id = self.known(params.session_id)?;
        let summary = self
            .agent
            .session_summary(session_id)
            .map_err(|error| RpcError::internal(error.to_string()))?;
        self.agent
            .restore_session(session_id, summary.generation, summary.revision)
            .map_err(|error| RpcError::internal(error.to_string()))?;
        Ok(Value::Object(serde_json::Map::new()))
    }

    fn delete(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: SessionIdParams = decode(params)?;
        let session_id = self.known(params.session_id)?;
        let snapshot = self
            .agent
            .snapshot(session_id)
            .map_err(|error| RpcError::internal(error.to_string()))?;
        self.agent
            .delete_session_confirmed(session_id, snapshot.generation, snapshot.revision)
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
        Ok(Value::Object(serde_json::Map::new()))
    }

    /// Every plugin row's status: what `/plugins` and the settings center
    /// read, and what turning a row on or off goes through.
    fn plugins_status(&mut self) -> Result<Value, RpcError> {
        to_value(self.agent.plugin_status())
    }

    /// The Skills the Agent offers, and — with a session — the ones it may
    /// use.
    fn skills_list(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: SessionListSkillsParams = decode(params)?;
        let catalog = match params.session_id {
            Some(session_id) => {
                let session_id = self.known(session_id)?;
                self.agent.list_skills_for_session(session_id)
            }
            None => self.agent.list_skills(),
        }
        .map_err(|error| RpcError::internal(error.to_string()))?;
        to_value(catalog)
    }

    /// The installed packages and the marketplaces they come from.
    async fn packages_status(&mut self) -> Result<Value, RpcError> {
        let packages = self
            .agent
            .packages()
            .await
            .map_err(|error| RpcError::internal(error.to_string()))?;
        let marketplaces = self
            .agent
            .marketplaces()
            .await
            .map_err(|error| RpcError::internal(error.to_string()))?;
        to_value(serde_json::json!({
            "packages": packages,
            "marketplaces": marketplaces,
        }))
    }

    /// The MCP servers' status, which the interface's MCP page shows.
    async fn mcp_snapshot(&mut self) -> Result<Value, RpcError> {
        let snapshot = self
            .agent
            .mcp_snapshot()
            .await
            .map_err(|error| RpcError::internal(error.to_string()))?;
        to_value(snapshot)
    }

    /// Where a turn's events go. A turn is only started once a carrier is
    /// serving, so the sender is there; the fallback keeps the type total.
    fn sink(&self) -> Arc<dyn AgentEventSink> {
        let outbound = match &self.outbound {
            Some(outbound) => outbound.clone(),
            None => tokio::sync::mpsc::unbounded_channel().0,
        };
        EventForwarder::new(
            outbound,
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
