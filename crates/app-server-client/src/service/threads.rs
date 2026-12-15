//! A peer can answer one authorized operation on each connection. Dropping
//! a wait closes its own carrier and cannot interrupt another ongoing write.
//! Reuse the configured SSH forward across connections to this peer.
use std::time::Duration;

use hanafubuki_agent_app_server_protocol::threads::{
    ThreadCall, ThreadHandshake, ThreadReply, ThreadRequest,
};
use hanafubuki_agent_foundation::cancellation::CancellationToken;

use super::{connection, Live, RemoteAgentService, RemoteConfig};

pub struct ThreadClient {
    service: RemoteAgentService,
    expected_node: String,
}

pub struct ThreadConnection {
    live: Live,
    config: RemoteConfig,
    pub identity: ThreadHandshake,
}

impl ThreadClient {
    pub fn new(config: RemoteConfig, expected_node: String) -> Result<Self, String> {
        if config
            .token
            .as_deref()
            .is_none_or(|value| value.trim().is_empty())
        {
            return Err("The thread peer needs its own outbound key".into());
        }
        config.validate_thread_endpoint()?;
        Ok(Self {
            service: RemoteAgentService::rejecting(config, CancellationToken::default()),
            expected_node,
        })
    }

    /// Connect and inspect permissions without accessing any history.
    pub async fn connect(&self) -> Result<ThreadConnection, String> {
        let timeout = Duration::from_secs(self.service.config.request_timeout_seconds);
        tokio::time::timeout(timeout, self.open())
            .await
            .map_err(|_| "Thread peer connection timed out")?
    }

    async fn open(&self) -> Result<ThreadConnection, String> {
        let service = &self.service;
        let (url, tunnel) = service.endpoint().await?;
        let mut handlers = service.handlers();
        handlers.threads = true;
        let mut live = connection::connect(
            &url,
            &service.config,
            handlers,
            tunnel,
            service.channels.clone(),
        )
        .await?;
        let identity = live.threads.take().ok_or("No thread identity returned")?;
        if identity.node_id != self.expected_node {
            return Err(
                "The endpoint now serves another thread node. Verify the identity and pair again."
                    .into(),
            );
        }
        Ok(ThreadConnection {
            live,
            config: (*service.config).clone(),
            identity,
        })
    }
}

impl Drop for ThreadClient {
    fn drop(&mut self) {
        self.service.stop();
    }
}

impl ThreadConnection {
    /// A transport error after submission is ambiguous. Never replay a write
    /// here. A sender can check its operation ID with a separate receipt call.
    pub async fn call(mut self, call: ThreadCall) -> Result<ThreadReply, String> {
        let method = call.request.method();
        if !self.identity.permissions.allows(method) {
            return Err(format!("The thread peer has not granted {method}"));
        }
        if let ThreadRequest::Wait { timeout_ms, .. } = &call.request {
            self.config.request_timeout_seconds = self
                .config
                .request_timeout_seconds
                .saturating_add(timeout_ms.div_ceil(1000));
        }
        let params = serde_json::to_value(call).map_err(|_| "Invalid thread request")?;
        let reply = connection::request(
            &self.live.shared,
            &self.live.writer,
            method,
            params,
            &self.config,
        )
        .await?;
        serde_json::from_value(reply).map_err(|_| "Invalid thread reply".into())
    }
}
