use super::*;
use hanafubuki_agent_app_server_protocol::RequestId;

impl AppServer {
    pub(super) async fn task_view(&self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: SessionIdParams = decode(params)?;
        let session = self.known(params.session_id)?;
        to_value(
            self.agent
                .task_view(session)
                .await
                .map_err(|e| RpcError::internal(e.to_string()))?,
        )
    }

    pub(super) fn terminal_output(&self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: hanafubuki_agent_app_server_protocol::payload::TerminalOutputParams<
            hanafubuki_agent::AgentTerminalTarget,
        > = decode(params)?;
        let root = self.known(params.session_id)?;
        to_value(
            self.agent
                .terminal_output(root, params.target, params.offset)
                .map_err(|e| RpcError::internal(e.to_string()))?,
        )
    }

    pub(super) fn control_task(
        &self,
        id: RequestId,
        params: Option<Value>,
    ) -> Result<(), RpcError> {
        let params: hanafubuki_agent_app_server_protocol::payload::BackgroundControlParams<
            hanafubuki_agent::AgentTaskAction,
        > = decode(params)?;
        let root = self.controlled(params.session_id)?;
        let agent = self.agent.clone();
        let resume = matches!(params.action, hanafubuki_agent::AgentTaskAction::Resume);
        let work = async move {
            agent
                .control_task(root, params.action)
                .await
                .map_err(|e| RpcError::internal(e.to_string()))?;
            Ok(Value::Null)
        };
        if resume {
            self.spawn_work(id, work)
        } else {
            self.spawn_cleanup(id, work)
        }
    }

    pub(super) fn terminals(&self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: SessionIdParams = decode(params)?;
        let session = self.known(params.session_id)?;
        to_value(
            self.agent
                .list_background_terminals(session)
                .map_err(|e| RpcError::internal(e.to_string()))?,
        )
    }

    pub(super) fn stop_terminals(
        &self,
        id: RequestId,
        params: Option<Value>,
    ) -> Result<(), RpcError> {
        let params: SessionIdParams = decode(params)?;
        let session = self.controlled(params.session_id)?;
        let agent = self.agent.clone();
        self.spawn_cleanup(id, async move {
            let outcome = tokio::task::spawn_blocking(move || {
                agent.stop_background_terminals_confirmed(session)
            })
            .await
            .map_err(|e| RpcError::internal(e.to_string()))?
            .map_err(|e| RpcError::internal(e.to_string()))?;
            to_value(outcome)
        })
    }
}
