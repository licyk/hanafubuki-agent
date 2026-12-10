use super::{decode, Admin};
use hanafubuki_agent::{
    AgentMemoryStatus, AgentProviderModelCatalogRequest, AgentProviderModelCatalogResult,
    McpApplicationSnapshot, McpOAuthCallbackRequest, McpOAuthCancelRequest, McpOAuthLogin,
    McpOAuthLoginRequest, McpServerId, SkillCatalogSnapshot,
};
use hanafubuki_agent_app_server_client::BrowserCallback;
use hanafubuki_agent_app_server_protocol::method;
impl Admin {
    pub(crate) async fn memory_status(&self) -> Result<AgentMemoryStatus, String> {
        match self {
            Self::Embedded(h) => h.memory_status(),
            Self::Daemon { service, .. } => decode(service.memory_status().await?),
        }
    }
    pub(crate) async fn reset_memory(&self, generation: u64) -> Result<(), String> {
        match self {
            Self::Embedded(h) => h.reset_memory(generation).map(drop),
            Self::Daemon { service, .. } => service.reset_memory(generation).await.map(drop),
        }
    }
    pub(crate) async fn list_skills(&self) -> Result<SkillCatalogSnapshot, String> {
        match self {
            Self::Embedded(h) => h.list_skills(),
            Self::Daemon { service, .. } => decode(service.list_skills(None).await?),
        }
    }
    pub(crate) async fn mcp_snapshot(&self) -> Result<McpApplicationSnapshot, String> {
        match self {
            Self::Embedded(h) => h.mcp_snapshot().await,
            Self::Daemon { service, .. } => decode(service.mcp_snapshot().await?),
        }
    }
    pub(crate) async fn list_provider_models(
        &self,
        request: AgentProviderModelCatalogRequest,
    ) -> Result<Vec<AgentProviderModelCatalogResult>, String> {
        match self {
            Self::Embedded(h) => h.list_provider_models(request).await,
            Self::Daemon { service, .. } => {
                service
                    .request(
                        method::METHOD_PROVIDERS_MODELS,
                        &serde_json::json!({"providerIds":request.provider_ids}),
                    )
                    .await
            }
        }
    }
    pub(crate) async fn mcp_login(
        &self,
        server_id: McpServerId,
        open: impl FnOnce(&str) + Send,
    ) -> Result<McpApplicationSnapshot, String> {
        let service = match self {
            Self::Daemon { service, .. } => service,
            Self::Embedded(h) => {
                return h
                    .mcp_oauth_login(server_id, open, async {
                        let _ = tokio::signal::ctrl_c().await;
                    })
                    .await
            }
        };
        let listener = BrowserCallback::bind().await?;
        let login: McpOAuthLogin = service
            .request(
                method::METHOD_MCP_OAUTH_START,
                &McpOAuthLoginRequest {
                    server_id: server_id.clone(),
                    redirect_uri: listener.redirect_uri(),
                },
            )
            .await?;
        open(&login.authorization_url);
        match listener
            .wait(async {
                let _ = tokio::signal::ctrl_c().await;
            })
            .await
        {
            Ok(callback_url) => {
                service
                    .request::<_, ()>(
                        method::METHOD_MCP_OAUTH_COMPLETE,
                        &McpOAuthCallbackRequest {
                            server_id,
                            flow_id: login.flow_id,
                            callback_url,
                        },
                    )
                    .await?
            }
            Err(e) => {
                let _ = service
                    .request::<_, ()>(
                        method::METHOD_MCP_OAUTH_CANCEL,
                        &McpOAuthCancelRequest {
                            server_id,
                            flow_id: login.flow_id,
                        },
                    )
                    .await;
                return Err(e);
            }
        }
        self.mcp_snapshot().await
    }
}
