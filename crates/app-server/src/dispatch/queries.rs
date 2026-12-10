//! Provider discovery and browser authorization can wait on other servers while
//! the connection delivers approval decisions and turn events.
use super::*;

pub(super) async fn run(
    agent: &AgentApplicationService,
    method: &str,
    params: Option<Value>,
) -> Result<Value, RpcError> {
    match method {
        method::METHOD_PROVIDERS_MODELS => to_value(
            agent
                .list_provider_models(decode(params)?)
                .await
                .map_err(RpcError::internal)?,
        ),
        method::METHOD_MCP_OAUTH_START => to_value(
            agent
                .mcp_oauth_start(decode(params)?)
                .await
                .map_err(RpcError::internal)?,
        ),
        method::METHOD_MCP_OAUTH_COMPLETE => {
            agent
                .mcp_oauth_complete(decode(params)?)
                .await
                .map_err(RpcError::internal)?;
            Ok(Value::Null)
        }
        method::METHOD_MCP_OAUTH_CANCEL => {
            agent
                .mcp_oauth_cancel(decode(params)?)
                .await
                .map_err(RpcError::internal)?;
            Ok(Value::Null)
        }
        _ => Err(RpcError::method_not_found(method)),
    }
}

impl AppServer {
    pub(super) fn query(
        &self,
        id: hanafubuki_agent_app_server_protocol::RequestId,
        method: String,
        params: Option<Value>,
    ) {
        if let Some(outbound) = self.outbound.clone() {
            let agent = self.agent.clone();
            tokio::spawn(async move {
                let result = run(&agent, &method, params).await;
                let _ = outbound.send(match result {
                    Ok(value) => Frame::response(id, value),
                    Err(error) => Frame::error(id, error),
                });
            });
        }
    }
}
