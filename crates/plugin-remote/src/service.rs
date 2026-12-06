//! `RemoteAgentService` (ctx key `remoteAgent`): the host API a host
//! application drives a deepseek-harness agent through. It owns at most one
//! connection; the peer serves one runtime per connection.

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
use crate::protocol::QueryOutcome;
use crate::question::{DismissAll, QuestionAnswerer};
use crate::tunnel::{Tunnel, TunnelLease, TunnelState};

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

    /// Queues `text` as a prompt in `session_id` and returns the peer's
    /// receipt. The turn's progress arrives as [`Self::subscribe`] events.
    pub async fn prompt(&self, session_id: &str, text: &str) -> Result<PromptReceipt, String> {
        let result = self
            .submit(protocol::SESSION_PROMPT, session_id, text, None)
            .await?;
        let receipt: protocol::PromptResult = serde_json::from_value(result)
            .map_err(|error| format!("the peer's prompt receipt was not understood: {error}"))?;
        Ok(PromptReceipt {
            session_id: session_id.to_string(),
            message_id: receipt.message_id,
        })
    }

    /// Submits `text` as a query in `session_id`: the peer routes a native
    /// command (`/compact`, `/plan`, …) and answers with what it settled as,
    /// else queues the text as an ordinary prompt.
    pub async fn query(
        &self,
        session_id: &str,
        text: &str,
        time_zone: Option<&str>,
    ) -> Result<QueryOutcome, String> {
        let result = self
            .submit(protocol::SESSION_QUERY, session_id, text, time_zone)
            .await?;
        QueryOutcome::decode(&result)
    }

    async fn submit(
        &self,
        method: &str,
        session_id: &str,
        text: &str,
        time_zone: Option<&str>,
    ) -> Result<Value, String> {
        let (shared, writer) = self.handle()?;
        let params = serde_json::to_value(protocol::SessionInputParams {
            session_id,
            content_blocks: vec![protocol::ContentBlock::Text {
                text: text.to_string(),
            }],
            time_zone,
        })
        .map_err(|error| format!("the {method} parameters could not be encoded: {error}"))?;
        connection::request(&shared, &writer, method, params, &self.config).await
    }

    /// Restores a persisted session; the peer sends no history again.
    pub async fn resume(&self, session_id: &str) -> Result<(), String> {
        let (shared, writer) = self.handle()?;
        let params = serde_json::to_value(protocol::SessionResumeParams { session_id })
            .map_err(|error| format!("the resume could not be encoded: {error}"))?;
        connection::request(
            &shared,
            &writer,
            protocol::SESSION_RESUME,
            params,
            &self.config,
        )
        .await
        .map(|_| ())
    }

    /// Blocks until the session's current turn ends.
    pub async fn wait(&self, session_id: &str) -> Result<(), String> {
        let (shared, writer) = self.handle()?;
        let params = serde_json::to_value(protocol::SessionIdParams { session_id })
            .map_err(|error| format!("the wait could not be encoded: {error}"))?;
        connection::request(
            &shared,
            &writer,
            protocol::SESSION_WAIT,
            params,
            &self.config,
        )
        .await
        .map(|_| ())
    }

    /// The session's working directory on the peer.
    pub async fn working_directory(&self, session_id: &str) -> Result<Option<String>, String> {
        let (shared, writer) = self.handle()?;
        let params = serde_json::to_value(protocol::SessionIdParams { session_id })
            .map_err(|error| format!("the request could not be encoded: {error}"))?;
        let result = connection::request(
            &shared,
            &writer,
            protocol::WORKING_DIRECTORY_GET,
            params,
            &self.config,
        )
        .await?;
        let parsed: protocol::WorkingDirectoryResult = serde_json::from_value(result)
            .map_err(|error| format!("the peer's answer was not understood: {error}"))?;
        Ok(parsed.cwd)
    }

    /// Sets the session's working directory on the peer.
    pub async fn set_working_directory(&self, session_id: &str, path: &str) -> Result<(), String> {
        let (shared, writer) = self.handle()?;
        let params = serde_json::to_value(protocol::WorkingDirectorySetParams { session_id, path })
            .map_err(|error| format!("the request could not be encoded: {error}"))?;
        connection::request(
            &shared,
            &writer,
            protocol::WORKING_DIRECTORY_SET,
            params,
            &self.config,
        )
        .await
        .map(|_| ())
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
            protocol::SHUTDOWN,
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

    fn handle(&self) -> Result<(Arc<Shared>, Writer), String> {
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
