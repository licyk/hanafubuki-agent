#[cfg(test)]
use super::Local;
use super::{BackendFuture, Remote};
use hanafubuki_agent_app_server_protocol::method;
use hanafubuki_agent_client_types::{
    McpOAuthCallbackRequest, McpOAuthCancelRequest, McpOAuthLoginRequest,
};
use hanafubuki_agent_mcp::McpOAuthLogin;

pub trait McpOAuthBackend {
    fn oauth_start(&self, request: McpOAuthLoginRequest) -> BackendFuture<'_, McpOAuthLogin>;
    fn oauth_complete(&self, request: McpOAuthCallbackRequest) -> BackendFuture<'_, ()>;
    fn oauth_cancel(&self, request: McpOAuthCancelRequest) -> BackendFuture<'_, ()>;
}

#[cfg(test)]
impl McpOAuthBackend for Local {
    fn oauth_start(&self, request: McpOAuthLoginRequest) -> BackendFuture<'_, McpOAuthLogin> {
        Box::pin(async move { self.agent.mcp_oauth_start(request).await })
    }
    fn oauth_complete(&self, request: McpOAuthCallbackRequest) -> BackendFuture<'_, ()> {
        Box::pin(async move { self.agent.mcp_oauth_complete(request).await.map(|_| ()) })
    }
    fn oauth_cancel(&self, request: McpOAuthCancelRequest) -> BackendFuture<'_, ()> {
        Box::pin(async move { self.agent.mcp_oauth_cancel(request).await.map(|_| ()) })
    }
}

impl McpOAuthBackend for Remote {
    fn oauth_start(&self, request: McpOAuthLoginRequest) -> BackendFuture<'_, McpOAuthLogin> {
        Box::pin(async move {
            self.service
                .request(method::METHOD_MCP_OAUTH_START, &request)
                .await
        })
    }
    fn oauth_complete(&self, request: McpOAuthCallbackRequest) -> BackendFuture<'_, ()> {
        Box::pin(async move {
            self.service
                .request(method::METHOD_MCP_OAUTH_COMPLETE, &request)
                .await
        })
    }
    fn oauth_cancel(&self, request: McpOAuthCancelRequest) -> BackendFuture<'_, ()> {
        Box::pin(async move {
            self.service
                .request(method::METHOD_MCP_OAUTH_CANCEL, &request)
                .await
        })
    }
}
