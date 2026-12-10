//! Once accepted, admission belongs to the runtime. The response can be recovered on another connection.
use super::{decode, to_value, AppServer, RpcError, Value};
use hanafubuki_agent::{AgentInputReceipt, AgentInputState, AgentSubmittedInput};
use hanafubuki_agent_app_server_protocol::{
    frame::RequestId,
    input::{InputId, SessionInput, SubmitInput},
    payload::SessionIdParams,
};

impl AppServer {
    pub(super) fn submit_input(
        &self,
        id: RequestId,
        params: Option<Value>,
    ) -> Result<(), RpcError> {
        let params: SubmitInput = decode(params)?;
        let session = self.known(params.session_id)?;
        let input = match params.input {
            SessionInput::Message { content_blocks } => {
                AgentSubmittedInput::Message(super::turns::message(content_blocks)?)
            }
            SessionInput::Shell { command } => AgentSubmittedInput::Shell(command),
        };
        let agent = self.agent.clone();
        let sink = self.sink();
        let routes = self.routes.clone();
        self.spawn_work(id, async move {
            let observe = std::sync::Arc::new(move |receipt: AgentInputReceipt| {
                if let Some((outbound, _)) = routes.route(session.value()) {
                    let frame = hanafubuki_agent_app_server_protocol::frame::Frame::notification(
                        hanafubuki_agent_app_server_protocol::method::METHOD_INPUT_CHANGED,
                        Some(serde_json::json!({"sessionId": session.value(), "receipt": receipt})),
                    );
                    let _ = outbound.send(frame);
                }
            });
            let mut ticket = agent
                .accept_input(
                    session,
                    params.operation_id,
                    input,
                    params.when_idle,
                    sink,
                    observe,
                )
                .map_err(RpcError::internal)?;
            let state = if params.wait_for_admission {
                ticket
                    .changes
                    .wait_for(|state| {
                        !matches!(state, AgentInputState::Queued | AgentInputState::Submitting)
                    })
                    .await
                    .map_err(|_| RpcError::internal("input admission stopped"))?
                    .clone()
            } else {
                ticket.changes.borrow().clone()
            };
            to_value(AgentInputReceipt {
                id: ticket.id,
                draft: ticket.draft,
                state,
            })
        })
    }

    pub(super) fn input_receipts(&self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: SessionIdParams = decode(params)?;
        to_value(self.agent.input_receipts(self.known(params.session_id)?))
    }

    pub(super) fn release_input(&self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: InputId = decode(params)?;
        self.agent
            .release_input(
                self.known(params.session_id)?,
                &params.operation_id,
                params.queued_only,
            )
            .map_err(RpcError::internal)?;
        Ok(serde_json::json!({}))
    }
}
