use super::*;
use hanafubuki_agent_app_server_protocol::payload::SessionExportFileParams;
use hanafubuki_agent_app_server_protocol::RequestId;

impl AppServer {
    pub(super) async fn read_transcript_command(
        &self,
        command: &str,
        params: Option<Value>,
    ) -> Result<Value, RpcError> {
        let params: SessionIdParams = decode(params)?;
        let id = self.known(params.session_id)?;
        let read = |e: hanafubuki_agent::AgentError| RpcError::internal(e.to_string());
        match command {
            method::METHOD_SESSION_EXPORT => {
                to_value(self.agent.export_session_markdown(id).map_err(read)?)
            }
            method::METHOD_SESSION_EXPORT_PATH => {
                to_value(self.agent.suggested_export_path(id).await.map_err(read)?)
            }
            method::METHOD_SESSION_LAST_ANSWER => {
                to_value(self.agent.last_assistant_answer(id).map_err(read)?)
            }
            method::METHOD_SESSION_CONTEXT => {
                to_value(self.agent.session_context(id).await.map_err(read)?)
            }
            method::METHOD_SESSION_COMPRESSION => {
                to_value(self.agent.compression_status(id).map_err(read)?)
            }
            _ => Err(RpcError::internal("unknown transcript command")),
        }
    }

    pub(super) fn export_file(
        &self,
        request: RequestId,
        params: Option<Value>,
    ) -> Result<(), RpcError> {
        let params: SessionExportFileParams = decode(params)?;
        let id = self.known(params.session_id)?;
        let agent = self.agent.clone();
        self.spawn_work(request, async move {
            to_value(
                agent
                    .export_session_file(id, params.path)
                    .await
                    .map_err(RpcError::internal)?,
            )
        })
    }

    pub(super) fn recap(&self, request: RequestId, params: Option<Value>) -> Result<(), RpcError> {
        let params: SessionIdParams = decode(params)?;
        let id = self.known(params.session_id)?;
        let agent = self.agent.clone();
        self.spawn_work(request, async move {
            to_value(
                agent
                    .recap_session(id)
                    .await
                    .map_err(|e| RpcError::internal(e.to_string()))?,
            )
        })
    }
}
