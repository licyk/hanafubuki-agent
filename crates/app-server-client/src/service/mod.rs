//! A client connection to the Agent application protocol.

mod extensions;
mod images;
mod manage;
mod session;
mod threads;
pub use threads::{ThreadCallError, ThreadClient, ThreadConnection};

use std::sync::Arc;

use hanafubuki_agent_foundation::cancellation::CancellationToken;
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

/// A tunnel this service started, kept so a reconnect reuses it.
type TunnelHandle = Arc<Tunnel>;

/// The host API for driving a served Agent.
#[derive(Clone)]
pub struct RemoteAgentService {
    config: Arc<RemoteConfig>,
    decider: Arc<dyn ApprovalDecider>,
    answerer: Arc<dyn QuestionAnswerer>,
    cancellation: CancellationToken,
    live: Arc<Mutex<Option<Live>>>,
    instance: Arc<Mutex<Option<String>>>,
    tunnel: Arc<Mutex<Option<TunnelHandle>>>,
    /// What every connection of this service hands on to: the peer's
    /// notifications — one channel for the service rather than one per
    /// connection, so a subscriber keeps listening across a reconnect — and
    /// where each driven session has been followed to, which is where that
    /// reconnect resumes from.
    channels: crate::channel::Channels,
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
        let instance = Arc::new(Mutex::new(config.expected_instance.clone()));
        Self {
            config: Arc::new(config),
            decider,
            answerer,
            cancellation,
            instance,
            live: Arc::new(Mutex::new(None)),
            tunnel: Arc::new(Mutex::new(None)),
            channels: crate::channel::Channels::new(),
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

    fn handlers(&self) -> connection::ClientHandlers {
        connection::ClientHandlers {
            threads: false,
            decider: self.decider.clone(),
            answerer: self.answerer.clone(),
            cancellation: self.cancellation.clone(),
        }
    }

    /// The configured endpoint, for a caller that wants to report it.
    pub fn url(&self) -> String {
        crate::endpoint::label(&self.config.url, self.config.mode)
    }

    /// How this service reaches the peer.
    pub fn mode(&self) -> RemoteMode {
        self.config.mode
    }

    /// The named servers the row was configured with
    /// (`[pluginOptions.remote.servers.<name>]`): what `/remote <name>` and
    /// `--connect <name>` switch between.
    pub fn server_names(&self) -> Vec<String> {
        self.config.servers.keys().cloned().collect()
    }

    /// The endpoint the named server `name` stands for, when one is
    /// configured.
    pub fn named_server(&self, name: &str) -> Option<RemoteConfig> {
        self.config.endpoint_named(name)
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
            self.handlers(),
            tunnel,
            self.channels.clone(),
        )
        .await?;
        self.verify_instance(&live.server)?;
        let connection = RemoteConnection {
            server: live.server_info(),
            url: crate::endpoint::label(&url, self.config.mode),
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
        let live = connection::connect_over(
            from_server,
            to_server,
            &self.config,
            self.handlers(),
            self.channels.clone(),
        )
        .await?;
        self.verify_instance(&live.server)?;
        let connection = RemoteConnection {
            server: live.server_info(),
            url: crate::endpoint::label(url, self.config.mode),
        };
        *self.live.lock() = Some(live);
        Ok(connection)
    }

    fn verify_instance(&self, server: &ServerInfo) -> Result<(), String> {
        let received = server
            .instance
            .as_ref()
            .map(|instance| instance.id.as_str());
        let mut expected = self.instance.lock();
        match (expected.as_deref(),received) {
            (Some(previous), current) if Some(previous)!=current => Err(format!("the endpoint now serves a different daemon instance (expected {previous}); open a new client to select its sessions")),
            (None,Some(id))=>{*expected=Some(id.to_string());Ok(())},
            _=>Ok(())
        }
    }

    /// The endpoint to dial, and the tunnel lease it is dialled through. The
    /// three modes differ only here: everything after this is one connection.
    async fn endpoint(&self) -> Result<(String, Option<TunnelLease>), String> {
        if !self.config.has_endpoint() {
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
            server: connection.server_info(),
            url: self.url(),
        })
    }

    /// What the peer said it is.
    pub fn server(&self) -> Option<ServerInfo> {
        self.live.lock().as_ref().map(|live| live.server_info())
    }

    pub async fn request<P: serde::Serialize, R: serde::de::DeserializeOwned>(
        &self,
        method: &str,
        params: &P,
    ) -> Result<R, String> {
        self.request_operation(method, params)
            .await?
            .map_err(|error| error.to_string())
    }

    /// A server reply (including rejection) is distinct from a lost or
    /// unreadable response to an operation that might already have run.
    pub async fn request_operation<P: serde::Serialize, R: serde::de::DeserializeOwned>(
        &self,
        method: &str,
        params: &P,
    ) -> Result<Result<R, crate::JsonRpcError>, String> {
        let (shared, writer) = self.handle()?;
        let params = serde_json::to_value(params).map_err(|e| e.to_string())?;
        match connection::request_frame(&shared, &writer, method, params, &self.config).await? {
            Ok(answer) => serde_json::from_value(answer)
                .map(Ok)
                .map_err(|e| format!("invalid {method} result: {e}")),
            Err(error) => Ok(Err(error)),
        }
    }

    /// The server distinguishes an unavailable plugin from a failed read.
    pub async fn request_feature<P: serde::Serialize, R: serde::de::DeserializeOwned>(
        &self,
        method: &str,
        params: &P,
    ) -> Result<Option<R>, String> {
        let (shared, writer) = self.handle()?;
        let params = serde_json::to_value(params).map_err(|e| e.to_string())?;
        match connection::request_frame(&shared, &writer, method, params, &self.config).await? {
            Ok(answer) => serde_json::from_value(answer)
                .map(Some)
                .map_err(|e| format!("invalid {method} result: {e}")),
            Err(error)
                if error.code
                    == Some(hanafubuki_agent_app_server_protocol::error::FEATURE_UNAVAILABLE) =>
            {
                Ok(None)
            }
            Err(error) => Err(error.to_string()),
        }
    }

    /// Queues text as a prompt in `session_id` and returns the server's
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
        self.create_session_with_options(
            hanafubuki_agent_app_server_protocol::SessionCreateParams {
                mode: mode.map(str::to_owned),
                role: role.map(str::to_owned),
                ..Default::default()
            },
        )
        .await
    }

    pub async fn create_session_with_options(
        &self,
        options: hanafubuki_agent_app_server_protocol::SessionCreateParams,
    ) -> Result<u64, String> {
        let result: hanafubuki_agent_app_server_protocol::SessionCreateResult = self
            .request(protocol::method::METHOD_SESSION_CREATE, &options)
            .await?;
        let session_id = result.session_id;
        // A session this client made is one it drives: a reconnect takes it
        // back over so a turn that ran while the client was away is not lost.
        self.drive(session_id);
        Ok(session_id)
    }

    /// Stops the session's running turn.
    pub async fn cancel(&self, session_id: u64) -> Result<(), String> {
        self.cancel_turn(session_id, None).await
    }

    pub async fn cancel_turn(
        &self,
        session_id: u64,
        turn: Option<hanafubuki_agent_app_server_protocol::payload::TurnIdentity>,
    ) -> Result<(), String> {
        let (shared, writer) = self.handle()?;
        let params = serde_json::to_value(
            hanafubuki_agent_app_server_protocol::payload::SessionCancelParams { session_id, turn },
        )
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
        self.steer_turn(session_id, text, None).await
    }

    pub async fn steer_turn(
        &self,
        session_id: u64,
        text: &str,
        turn: Option<hanafubuki_agent_app_server_protocol::payload::TurnIdentity>,
    ) -> Result<(u64, u64), String> {
        let (shared, writer) = self.handle()?;
        let params = serde_json::to_value(
            hanafubuki_agent_app_server_protocol::payload::SessionSteerParams {
                images: Vec::new(),
                session_id,
                text: text.into(),
                turn,
            },
        )
        .map_err(|error| error.to_string())?;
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
        self.set_workspace_roots(session_id, path, Vec::new())
            .await
            .map(drop)
    }

    /// The resulting roots, when reported by the server.
    pub async fn set_workspace_roots(
        &self,
        session_id: u64,
        path: &str,
        additional_roots: Vec<String>,
    ) -> Result<Vec<String>, String> {
        let result: protocol::WorkingDirectoryResult = self
            .request(
                protocol::method::METHOD_SESSION_WORKING_DIRECTORY_SET,
                &protocol::SessionWorkingDirectorySetParams {
                    session_id,
                    path: path.to_string(),
                    additional_roots,
                },
            )
            .await?;
        Ok(result.roots)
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
    /// The channel outlives a connection, so a subscriber taken before a drop
    /// keeps receiving once the worker has reconnected.
    pub fn subscribe(&self) -> Result<broadcast::Receiver<RemoteEvent>, String> {
        Ok(self.channels.events.subscribe())
    }

    pub fn driven_session_ids(&self) -> Vec<u64> {
        self.channels
            .driven
            .lock()
            .entries()
            .into_iter()
            .map(|(id, _)| id)
            .collect()
    }

    /// Whether this client drives `session_id`: one it resumed, which a
    /// reconnect takes back over.
    pub fn drives(&self, session_id: u64) -> bool {
        self.channels.driven.lock().drives(session_id)
    }

    /// Takes back the sessions this client was driving, after a drop.
    ///
    /// The peer kept running them: its turns did not stop because this side
    /// went away. So each is resumed from the last sequence this client
    /// handed on, and the events in the answer are re-broadcast to the
    /// subscribers that were already listening — the interface sees the rest
    /// of a turn it never saw start.
    ///
    /// A session the peer no longer has is dropped from the list rather than
    /// retried on every reconnect.
    pub async fn resume_driven(&self) -> Vec<(String, String)> {
        let driven = self.channels.driven.lock().entries();
        let mut refused = Vec::new();
        for (session_id, from) in driven {
            match self.resume_from(session_id, Some(from)).await {
                Ok(answer) => {
                    self.record_events(session_id, &answer);
                }
                Err(error) => refused.push((session_id.to_string(), error)),
            }
        }
        {
            let mut held = self.channels.driven.lock();
            for (session_id, _) in &refused {
                if let Ok(session_id) = session_id.parse::<u64>() {
                    held.forget(session_id);
                }
            }
        }
        refused
    }

    /// Notes that this client drives `session_id`, and the sequence it has
    /// handed on so far: a reconnect resumes from here.
    pub fn drive(&self, session_id: u64) {
        self.channels.driven.lock().drive(session_id);
    }

    /// Moves `session_id` on to `sequence`, which this client has now been
    /// handed on through.
    fn advance(&self, session_id: u64, sequence: u64) {
        self.channels.driven.lock().advance(session_id, sequence);
    }

    /// Re-broadcasts the events a resume answer carried, and moves the
    /// session's watermark on: what the answer ended at is where the next
    /// reconnect resumes from.
    fn record_events(&self, session_id: u64, answer: &Value) {
        if let Some(events) = answer.get("events").and_then(Value::as_array) {
            for event in events {
                let sequence = event.get("sequence").and_then(Value::as_u64).unwrap_or(0);
                // The service's channel, not the connection's: the subscriber
                // that was listening before the drop is on this one.
                let _ = self.channels.events.send(RemoteEvent::SessionEvent {
                    session_id: session_id.to_string(),
                    event: event.clone(),
                });
                self.channels.driven.lock().advance(session_id, sequence);
            }
        }
        if let Some(next) = answer.get("nextSequence").and_then(Value::as_u64) {
            self.channels
                .driven
                .lock()
                .advance(session_id, next.saturating_sub(1));
        }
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
        if let Some(live) = self.live.lock().take() {
            live.shared.fail_all("the client disconnected");
        }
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
