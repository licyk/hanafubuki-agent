//! `RemoteAgentService` (ctx key `remoteAgent`): the host API a host
//! application drives a deepseek-harness agent through. It owns at most one
//! connection; the peer serves one runtime per connection.

mod manage;
mod session;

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

/// The sessions this client drives, with the last sequence it handed on for
/// each. A reconnect works from here: the peer kept running them while this
/// side was away, so taking each back over is how their turns resume.
#[derive(Default)]
struct Driven {
    /// Each session's last sequence this client handed on.
    sessions: std::collections::BTreeMap<u64, u64>,
}

impl Driven {
    /// The sessions to resume, and where each resumes from.
    fn clone_entries(&self) -> Vec<(u64, u64)> {
        self.sessions.iter().map(|(id, at)| (*id, *at)).collect()
    }
}

/// The host API onto a remote deepseek-harness agent.
#[derive(Clone)]
pub struct RemoteAgentService {
    config: Arc<RemoteConfig>,
    decider: Arc<dyn ApprovalDecider>,
    answerer: Arc<dyn QuestionAnswerer>,
    cancellation: CancellationToken,
    live: Arc<Mutex<Option<Live>>>,
    tunnel: Arc<Mutex<Option<TunnelHandle>>>,
    /// The sessions to take back over after a drop.
    driven: Arc<Mutex<Driven>>,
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
            driven: Arc::new(Mutex::new(Driven::default())),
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
        let session_id = result
            .get("sessionId")
            .and_then(Value::as_u64)
            .ok_or_else(|| {
                format!(
                    "the server's session was not understood: {}",
                    protocol::snippet(&result)
                )
            })?;
        // A session this client made is one it drives: a reconnect takes it
        // back over so a turn that ran while the client was away is not lost.
        self.drive(session_id);
        Ok(session_id)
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
        let driven = self.driven.lock().clone_entries();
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
            let mut held = self.driven.lock();
            for (session_id, _) in &refused {
                if let Ok(session_id) = session_id.parse::<u64>() {
                    held.sessions.remove(&session_id);
                }
            }
        }
        refused
    }

    /// Notes that this client drives `session_id`, and the sequence it has
    /// handed on so far: a reconnect resumes from here.
    pub fn drive(&self, session_id: u64) {
        self.driven.lock().sessions.entry(session_id).or_insert(0);
    }

    /// Re-broadcasts the events a resume answer carried, and moves the
    /// session's watermark on: what the answer ended at is where the next
    /// reconnect resumes from.
    fn record_events(&self, session_id: u64, answer: &Value) {
        let Some(shared) = self.live.lock().as_ref().map(|live| live.shared.clone()) else {
            return;
        };
        if let Some(events) = answer.get("events").and_then(Value::as_array) {
            for event in events {
                let sequence = event.get("sequence").and_then(Value::as_u64).unwrap_or(0);
                shared.publish(RemoteEvent::SessionEvent {
                    session_id: session_id.to_string(),
                    event: event.clone(),
                });
                self.driven.lock().sessions.insert(session_id, sequence);
            }
        }
        if let Some(next) = answer.get("nextSequence").and_then(Value::as_u64) {
            self.driven
                .lock()
                .sessions
                .insert(session_id, next.saturating_sub(1));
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
