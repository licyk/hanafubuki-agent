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

impl AppServer {
    pub(super) fn session_feature(
        &self,
        id: hanafubuki_agent_app_server_protocol::RequestId,
        method: &str,
        params: Option<Value>,
    ) -> Result<(), RpcError> {
        use hanafubuki_agent_app_server_protocol::payload::{
            AdvisorActiveParams, AdvisorConsultParams,
        };
        let agent = self.agent.clone();
        let failure = |e: hanafubuki_agent::AgentError| RpcError::internal(e.to_string());
        match method {
            method::METHOD_ADVISOR_ACTIVE => {
                let p: AdvisorActiveParams = decode(params)?;
                let session = self.known(p.session_id)?;
                self.spawn_work(id, async move {
                    agent
                        .set_advisor_active(session, p.active)
                        .await
                        .map_err(failure)?;
                    Ok(Value::Null)
                })
            }
            method::METHOD_ADVISOR_CONSULT => {
                let p: AdvisorConsultParams = decode(params)?;
                let session = self.known(p.session_id)?;
                self.spawn_work(id, async move {
                    to_value(
                        agent
                            .consult_advisor(session, p.question, Default::default())
                            .await
                            .map_err(failure)?,
                    )
                })
            }
            method::METHOD_SESSION_THREAD_PROGRESS => {
                let p: hanafubuki_agent_app_server_protocol::threads::ThreadProgressParams =
                    decode(params)?;
                self.known(p.source_thread_id)?;
                self.spawn_work(id, async move {
                    to_value(agent.inspect_thread(p).await.map_err(RpcError::internal)?)
                })
            }
            method::METHOD_SESSION_THREAD_SEARCH => {
                let p: hanafubuki_agent_app_server_protocol::threads::ThreadSearchParams =
                    decode(params)?;
                self.known(p.source_thread_id)?;
                self.spawn_work(id, async move {
                    to_value(
                        agent
                            .search_peer_threads(p)
                            .await
                            .map_err(RpcError::internal)?,
                    )
                })
            }
            method::METHOD_SESSION_COMPOSER_PREDICTION => {
                let request: hanafubuki_agent::AgentComposerPredictionRequest = decode(params)?;
                self.controlled(request.session_id.value())?;
                self.spawn_work(id, async move {
                    to_value(agent.composer_prediction(request).await.map_err(failure)?)
                })
            }
            method::METHOD_SESSION_COMPOSER_PREDICTION_CANCEL => {
                let request: hanafubuki_agent::AgentComposerPredictionRequest = decode(params)?;
                self.controlled(request.session_id.value())?;
                agent.cancel_composer_prediction(request.session_id, request.composer_epoch);
                self.spawn_work(id, async move { Ok(Value::Null) })
            }
            method::METHOD_SESSION_TITLE_SUGGEST => {
                let p: SessionIdParams = decode(params)?;
                let session = self.known(p.session_id)?;
                self.spawn_work(id, async move {
                    to_value(
                        agent
                            .suggest_session_title(session)
                            .await
                            .map_err(failure)?,
                    )
                })
            }
            _ => Err(RpcError::method_not_found(method)),
        }
    }
}
