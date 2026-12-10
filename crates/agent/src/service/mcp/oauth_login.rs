// Derived from OpenAI Codex (https://github.com/openai/codex),
// `codex-rs/rmcp-client/src/perform_oauth_login.rs` at commit `57a808a392`.
// Copyright 2025 OpenAI. Licensed under the Apache License, Version 2.0
// (http://www.apache.org/licenses/LICENSE-2.0).
// Modified for hanafubuki-agent: a tokio listener reading the request head
// itself in place of `tiny_http`; the flow is `mcp_oauth_start` and
// `mcp_oauth_complete`, which checks the whole callback URL; the browser is
// opened by the caller, which also decides when to cancel.

//! The OAuth login of an MCP server through the browser, with the redirect
//! received on a loopback port.

use hanafubuki_agent_foundation::oauth_callback::BrowserCallback;
use std::future::Future;

use super::AgentMcpApplication;
use crate::{
    McpApplicationSnapshot, McpOAuthCallbackRequest, McpOAuthCancelRequest, McpOAuthLoginRequest,
};

impl AgentMcpApplication {
    pub async fn mcp_oauth_login(
        &self,
        server_id: hanafubuki_agent_mcp::McpServerId,
        open_url: impl FnOnce(&str) + Send,
        cancelled: impl Future<Output = ()> + Send,
    ) -> Result<McpApplicationSnapshot, String> {
        let listener = BrowserCallback::bind().await?;
        let login = self
            .mcp_oauth_start(McpOAuthLoginRequest {
                server_id: server_id.clone(),
                redirect_uri: listener.redirect_uri(),
            })
            .await?;
        open_url(&login.authorization_url);
        let callback = listener.wait(cancelled).await;
        match callback {
            Ok(callback_url) => {
                self.mcp_oauth_complete(McpOAuthCallbackRequest {
                    server_id,
                    flow_id: login.flow_id,
                    callback_url,
                })
                .await
            }
            Err(error) => {
                // The server would otherwise stay `authorizing` until the flow
                // expires; a flow already gone is no further error.
                let _ = self
                    .mcp_oauth_cancel(McpOAuthCancelRequest {
                        server_id,
                        flow_id: login.flow_id,
                    })
                    .await;
                Err(error)
            }
        }
    }
}
