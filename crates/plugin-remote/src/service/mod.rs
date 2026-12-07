//! `RemoteAgentService` (ctx key `remoteAgent`): the host API a host
//! application drives a deepseek-harness agent through. It owns at most one
//! connection; the peer serves one runtime per connection.

mod manage;

use std::sync::Arc;

use hanafubuki_agent_contracts::CancellationToken;
use parking_lot::Mutex;
use serde_json::Value;
use tokio::sync::broadcast;

use crate::config::{RemoteConfig, RemoteMode};
use crate::connection::{self, Live, Shared, Writer};
use crate::event::{
    ApprovalDecider, PromptReceipt, RejectAll, RemoteConnection, RemoteEvent, ServerInfo,
};
use crate::protocol;
use crate::question::{DismissAll, QuestionAnswerer};
use crate::tunnel::{Tunnel, TunnelLease, TunnelState};
use hanafubuki_agent_app_server_protocol::payload::SessionPromptParams;
use hanafubuki_agent_app_server_protocol::payload::SessionPromptResult;

/// The kardia service key the host reads this API under.
pub const REMOTE_AGENT_SERVICE: &str = "remoteAgent";

/// A tunnel this service started, kept so a reconnect reuses it.
type TunnelHandle = Arc<Tunnel>;

/// The host API onto a remote deepseek-harness agent.
#[derive(Clone)]
pub struct RemoteAgentService {
    config: Arc<RemoteConfig>,
    decider: Arc<dyn ApprovalDecider>,
    answerer: Arc<dyn QuestionAnswerer>,
    cancellation: CancellationToken,
    live: Arc<Mutex<Option<Live>>>,
    tunnel: Arc<Mutex<Option<TunnelHandle>>>,
}

impl RemoteAgentService {
    /// The service over `config`, deciding approvals with `decider` and
    /// answering the peer's questions with `answerer`.
    pub fn new(
        config: RemoteConfig,
        decider: Arc<dyn ApprovalDecider>,
        answerer: Arc<dyn QuestionAnswerer>,
        cancellation: CancellationToken,
    ) -> Self {
        Self {
            config: Arc::new(config),
            decider,
            answerer,
            cancellation,
            live: Arc::new(Mutex::new(None)),
            tunnel: Arc::new(Mutex::new(None)),
        }
    }

    /// The service that refuses every approval and dismisses every question,
    /// for a caller that configures neither.
    pub fn rejecting(config: RemoteConfig, cancellation: CancellationToken) -> Self {
        Self::new(
            config,
            Arc::new(RejectAll),
            Arc::new(DismissAll),
            cancellation,
        )
    }

    /// The configured endpoint, for a caller that wants to report it.
    pub fn url(&self) -> &str {
        &self.config.url
    }

    /// How this service reaches the peer.
    pub fn mode(&self) -> RemoteMode {
        self.config.mode
    }

    /// The SSH forward's state, for a host that shows it; `None` unless the
    /// mode is `tunnel`.
    pub fn tunnel_state(&self) -> Option<TunnelState> {
        self.tunnel.lock().as_ref().map(|tunnel| tunnel.state())
    }

    /// Opens the connection and initializes the peer's runtime. Idempotent:
    /// a live connection is returned as it is.
    pub async fn connect(&self) -> Result<RemoteConnection, String> {
        if let Some(connection) = self.connected() {
            return Ok(connection);
        }
        let (url, tunnel) = self.endpoint().await?;
        let live = connection::connect(
            &url,
            &self.config,
            self.decider.clone(),
            self.answerer.clone(),
            self.cancellation.clone(),
            tunnel,
        )
        .await?;
        let connection = RemoteConnection {
            server: live.server.clone(),
            url,
        };
        *self.live.lock() = Some(live);
        Ok(connection)
    }

    /// Connects over channels a host made: it runs `app-server` in this same
    /// process and hands both ends of the carrier over. What arrives and
    /// leaves is the same as over a socket, so nothing above this differs.
    pub async fn connect_over(
        &self,
        from_server: tokio::sync::mpsc::UnboundedReceiver<crate::frames::CarrierMessage>,
        to_server: tokio::sync::mpsc::UnboundedSender<crate::frames::CarrierMessage>,
        url: &str,
    ) -> Result<RemoteConnection, String> {
        if let Some(connection) = self.connected() {
            return Ok(connection);
        }
        let live = connection::connect_over(from_server, to_server, &self.config).await?;
        let connection = RemoteConnection {
            server: live.server.clone(),
            url: url.to_string(),
        };
        *self.live.lock() = Some(live);
        Ok(connection)
    }

    /// The endpoint to dial, and the tunnel lease it is dialled through. The
    /// three modes differ only here: everything after this is one connection.
    async fn endpoint(&self) -> Result<(String, Option<TunnelLease>), String> {
        if self.config.url.trim().is_empty() {
            return Err("the remote url is not configured".to_string());
        }
        if self.config.mode != RemoteMode::Tunnel {
            return Ok((self.config.url.clone(), None));
        }
        let tunnel = self.tunnel(&self.config.tunnel()?);
        let lease = tunnel.ensure().await?;
        let url = crate::tunnel::local_url(&self.config.url, lease.local_port());
        Ok((url, Some(lease)))
    }

    /// The tunnel this service runs, created on first use.
    fn tunnel(&self, config: &crate::config::TunnelConfig) -> TunnelHandle {
        let mut slot = self.tunnel.lock();
        slot.get_or_insert_with(|| Arc::new(Tunnel::new(config.clone())))
            .clone()
    }

    /// The live connection's description, when there is one.
    pub fn connected(&self) -> Option<RemoteConnection> {
        let mut live = self.live.lock();
        if live
            .as_ref()
            .is_some_and(|connection| connection.shared.closed_reason().is_some())
        {
            // The read loop marks a dropped connection; clearing it here is
            // what the reconnect worker watches for.
            *live = None;
        }
        live.as_ref().map(|connection| RemoteConnection {
            server: connection.server.clone(),
            url: self.config.url.clone(),
        })
    }

    /// What the peer said it is.
    pub fn server(&self) -> Option<ServerInfo> {
        self.live.lock().as_ref().map(|live| live.server.clone())
    }

    /// Queues `text` as a prompt in `session_id` and returns the server's
    /// receipt. The turn's progress arrives as [`Self::subscribe`] events.
    pub async fn prompt(&self, session_id: u64, text: &str) -> Result<PromptReceipt, String> {
        let result = self.submit(session_id, text, None).await?;
        let receipt: SessionPromptResult = serde_json::from_value(result)
            .map_err(|error| format!("the server's prompt receipt was not understood: {error}"))?;
        Ok(PromptReceipt {
            session_id: session_id.to_string(),
            turn_id: receipt.turn_id,
            generation: receipt.generation,
        })
    }

    /// Restores a persisted session; the server sends no history again. What
    /// was missed is read with [`Self::events`].
    pub async fn resume(&self, session_id: u64) -> Result<(), String> {
        let (shared, writer) = self.handle()?;
        let params = serde_json::to_value(protocol::SessionIdParams { session_id })
            .map_err(|error| format!("the resume could not be encoded: {error}"))?;
        connection::request(
            &shared,
            &writer,
            protocol::method::METHOD_SESSION_RESUME,
            params,
            &self.config,
        )
        .await
        .map(|_| ())
    }

    /// Archives a session on the peer, so its resume picker shows it there.
    pub async fn archive(&self, session_id: u64) -> Result<(), String> {
        self.session_lifecycle(protocol::method::METHOD_SESSION_ARCHIVE, session_id)
            .await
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

    /// Answers the approval `request_id` names.
    pub async fn answer_approval(
        &self,
        session_id: u64,
        turn_id: &str,
        generation: u64,
        request_id: u64,
        decision: protocol::ApprovalDecision,
    ) -> Result<(), String> {
        let (shared, writer) = self.handle()?;
        let params = serde_json::json!({
            "sessionId": session_id,
            "turnId": turn_id,
            "generation": generation,
            "requestId": request_id.to_string(),
            "decision": decision,
        });
        connection::request(
            &shared,
            &writer,
            protocol::method::METHOD_APPROVAL_ANSWER,
            params,
            &self.config,
        )
        .await
        .map(|_| ())
    }

    /// Answers the question `request_id` names.
    pub async fn answer_question(
        &self,
        session_id: u64,
        turn_id: &str,
        generation: u64,
        request_id: u64,
        answers: Value,
    ) -> Result<(), String> {
        let (shared, writer) = self.handle()?;
        let params = serde_json::json!({
            "sessionId": session_id,
            "turnId": turn_id,
            "generation": generation,
            "requestId": request_id.to_string(),
            "answers": answers,
            "cancelled": false,
        });
        connection::request(
            &shared,
            &writer,
            protocol::method::METHOD_QUESTION_ANSWER,
            params,
            &self.config,
        )
        .await
        .map(|_| ())
    }

    pub async fn create_session(
        &self,
        mode: Option<&str>,
        role: Option<&str>,
    ) -> Result<u64, String> {
        let (shared, writer) = self.handle()?;
        let params = serde_json::json!({ "mode": mode, "role": role });
        let result = connection::request(
            &shared,
            &writer,
            protocol::method::METHOD_SESSION_CREATE,
            params,
            &self.config,
        )
        .await?;
        result
            .get("sessionId")
            .and_then(Value::as_u64)
            .ok_or_else(|| {
                format!(
                    "the server's session was not understood: {}",
                    protocol::snippet(&result)
                )
            })
    }

    /// Stops the session's running turn.
    pub async fn cancel(&self, session_id: u64) -> Result<(), String> {
        let (shared, writer) = self.handle()?;
        let params = serde_json::to_value(protocol::SessionIdParams { session_id })
            .map_err(|error| format!("the cancel could not be encoded: {error}"))?;
        connection::request(
            &shared,
            &writer,
            protocol::method::METHOD_SESSION_CANCEL,
            params,
            &self.config,
        )
        .await
        .map(|_| ())
    }

    /// Steers the turn the session is running.
    pub async fn steer(&self, session_id: u64, text: &str) -> Result<(u64, u64), String> {
        let (shared, writer) = self.handle()?;
        let params = serde_json::json!({ "sessionId": session_id, "text": text });
        let result = connection::request(
            &shared,
            &writer,
            protocol::method::METHOD_SESSION_STEER,
            params,
            &self.config,
        )
        .await?;
        Ok((
            result
                .get("sequence")
                .and_then(Value::as_u64)
                .unwrap_or_default(),
            result
                .get("revision")
                .and_then(Value::as_u64)
                .unwrap_or_default(),
        ))
    }

    /// The session's working directory on the server.
    pub async fn working_directory(&self, session_id: u64) -> Result<Option<String>, String> {
        let (shared, writer) = self.handle()?;
        let params = serde_json::to_value(protocol::SessionIdParams { session_id })
            .map_err(|error| format!("the request could not be encoded: {error}"))?;
        let result = connection::request(
            &shared,
            &writer,
            protocol::method::METHOD_SESSION_WORKING_DIRECTORY_GET,
            params,
            &self.config,
        )
        .await?;
        let parsed: protocol::WorkingDirectoryResult = serde_json::from_value(result)
            .map_err(|error| format!("the server's answer was not understood: {error}"))?;
        Ok(parsed.cwd)
    }

    /// Sets the session's working directory on the server.
    pub async fn set_working_directory(&self, session_id: u64, path: &str) -> Result<(), String> {
        let (shared, writer) = self.handle()?;
        let params = serde_json::to_value(protocol::SessionWorkingDirectorySetParams {
            session_id,
            path: path.to_string(),
        })
        .map_err(|error| format!("the request could not be encoded: {error}"))?;
        connection::request(
            &shared,
            &writer,
            protocol::method::METHOD_SESSION_WORKING_DIRECTORY_SET,
            params,
            &self.config,
        )
        .await
        .map(|_| ())
    }

    async fn submit(
        &self,
        session_id: u64,
        text: &str,
        time_zone: Option<&str>,
    ) -> Result<Value, String> {
        let (shared, writer) = self.handle()?;
        let params = serde_json::to_value(SessionPromptParams {
            session_id,
            content_blocks: vec![protocol::ContentBlock::Text {
                text: text.to_string(),
            }],
            time_zone: time_zone.map(str::to_string),
        })
        .map_err(|error| format!("the prompt parameters could not be encoded: {error}"))?;
        connection::request(
            &shared,
            &writer,
            protocol::method::METHOD_SESSION_PROMPT,
            params,
            &self.config,
        )
        .await
    }

    /// A subscription to the peer's notifications. Every session the peer
    /// serves is reported, so a subscriber filters by [`RemoteEvent::session_id`].
    pub fn subscribe(&self) -> Result<broadcast::Receiver<RemoteEvent>, String> {
        Ok(self.handle()?.0.subscribe())
    }

    /// Asks the peer to shut its runtime down, then closes the connection.
    pub async fn shutdown(&self) -> Result<(), String> {
        let Some((shared, writer)) = self.live.lock().as_ref().map(handle_of) else {
            return Ok(());
        };
        let answer = connection::request(
            &shared,
            &writer,
            protocol::method::METHOD_SHUTDOWN,
            Value::Object(serde_json::Map::new()),
            &self.config,
        )
        .await;
        *self.live.lock() = None;
        answer.map(|_| ())
    }

    /// Drops the connection without asking the peer to stop.
    pub fn disconnect(&self) {
        *self.live.lock() = None;
    }

    /// Drops the connection and the tunnel: called when the row stops, so no
    /// ssh child outlives the plugin that started it.
    pub fn stop(&self) {
        self.disconnect();
        let tunnel = self.tunnel.lock().take();
        if let Some(tunnel) = tunnel {
            tunnel.stop();
        }
    }

    pub(super) fn handle(&self) -> Result<(Arc<Shared>, Writer), String> {
        self.live
            .lock()
            .as_ref()
            .map(handle_of)
            .ok_or_else(|| "the remote agent is not connected".to_string())
    }
}

fn handle_of(live: &Live) -> (Arc<Shared>, Writer) {
    (live.shared.clone(), live.writer.clone())
}
