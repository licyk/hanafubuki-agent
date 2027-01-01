use hanafubuki_agent::extensions::{ActionContext, ActionId};
use hanafubuki_agent_app_server_protocol::{
    extensions::{InvokeExtension, ListExtensions, ListStatusWidgets},
    RequestId,
};

use super::{decode, to_value, AppServer, RpcError, Value};

impl AppServer {
    pub(super) async fn list_extensions(&self, params: Option<Value>) -> Result<Value, RpcError> {
        let _: ListExtensions = decode(params)?;
        to_value(self.agent.extension_catalog().await)
    }

    pub(super) async fn list_status_widgets(
        &self,
        params: Option<Value>,
    ) -> Result<Value, RpcError> {
        let _: ListStatusWidgets = decode(params)?;
        to_value(self.agent.status_widgets().await)
    }

    pub(super) fn invoke_extension(
        &self,
        id: RequestId,
        params: Option<Value>,
    ) -> Result<(), RpcError> {
        let request: InvokeExtension = decode(params)?;
        let context = ActionContext {
            session: request.session_id.map(|id| self.known(id)).transpose()?,
            argument: request.argument,
            continuation: request.continuation,
            cancellation: self.extension_calls.child(),
        };
        let agent = self.agent.clone();
        self.spawn_work(id, async move {
            let id = ActionId {
                owner: request.owner,
                local_id: request.local_id,
            };
            let outcome = agent
                .invoke_extension(request.revision, &id, context)
                .await
                .map_err(RpcError::internal)?;
            to_value(outcome)
        })
    }
}
