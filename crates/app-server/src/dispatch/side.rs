use super::*;
use hanafubuki_agent_app_server_protocol::{
    payload::{SideCloseParams, SideCreateParams, SidePromptParams},
    RequestId,
};

impl AppServer {
    pub(super) fn side_create(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: SideCreateParams = decode(params)?;
        let parent = self.controlled(params.session_id)?;
        let persistence = if params.saved {
            hanafubuki_agent::AgentSessionPersistence::Durable
        } else {
            hanafubuki_agent::AgentSessionPersistence::Ephemeral
        };
        let snapshot = self
            .agent
            .create_side_conversation(parent, persistence)
            .map_err(|e| RpcError::internal(e.to_string()))?;
        self.hold(snapshot.id);
        to_value(snapshot)
    }
    pub(super) fn side_close(
        &self,
        request: RequestId,
        params: Option<Value>,
    ) -> Result<(), RpcError> {
        let params: SideCloseParams = decode(params)?;
        let id = self.controlled(params.session_id)?;
        let agent = self.agent.clone();
        self.spawn_cleanup(request, async move {
            let result: Result<(), hanafubuki_agent::AgentError> = async {
                agent.close_side_conversation(id).await?;
                if params.archive {
                    let snapshot = agent.snapshot(id)?;
                    agent.archive_session(id, snapshot.generation, snapshot.revision)?;
                }
                Ok(())
            }
            .await;
            result.map_err(|e| RpcError::internal(e.to_string()))?;
            Ok(Value::Null)
        })
    }
    pub(super) fn side_list(&self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: SessionIdParams = decode(params)?;
        let parent = self.known(params.session_id)?;
        to_value(
            self.agent
                .saved_side_conversations(parent)
                .map_err(|e| RpcError::internal(e.to_string()))?,
        )
    }
    pub(super) fn side_prompt(&self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: SidePromptParams = decode(params)?;
        let parent = self.controlled(params.session_id)?;
        to_value(
            self.agent
                .side_prompt(parent, AgentSessionId::new(params.side_id))
                .map_err(|e| RpcError::internal(e.to_string()))?,
        )
    }
}
