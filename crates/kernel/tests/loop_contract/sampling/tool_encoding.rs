//! The tool kinds a route is sent: what the person configured for its model
//! and what its refusals taught it, both taken before the step is planned.

use super::*;
use crate::support::freeform_tool::{mount_freeform_tool, FREEFORM_TOOL};

/// A scripted model over the Responses protocol, whose decoder takes
/// freeform tools: the route these tests narrow.
#[derive(Clone)]
struct ResponsesScriptedModel {
    inner: ScriptedEventModel,
}

impl ResponsesScriptedModel {
    fn new(responses: impl IntoIterator<Item = Vec<ModelResult<ModelEvent>>>) -> Self {
        Self {
            inner: ScriptedEventModel::new(responses),
        }
    }

    fn requests(&self) -> Vec<ModelRequest> {
        self.inner.requests()
    }
}

impl ModelPort for ResponsesScriptedModel {
    fn tool_capabilities(&self) -> hanafubuki_agent_tool_contracts::ToolProviderCapabilities {
        hanafubuki_agent_model_api::ModelApiProtocol::Responses.tool_capabilities()
    }

    /// The route the learned fact is kept for; without one, a refusal
    /// teaches nothing.
    fn route_key(&self, model: &str) -> Option<hanafubuki_agent_model_api::ModelRouteKey> {
        Some(hanafubuki_agent_model_api::ModelRouteKey::new(
            hanafubuki_agent_model_api::ModelApiProtocol::Responses,
            &hanafubuki_agent_model_api::ModelEndpoint::parse("https://narrow.test/v1").unwrap(),
            model,
        ))
    }

    fn stream(
        &self,
        request: ModelRequest,
        cancellation: CancellationToken,
    ) -> ModelFuture<'_, ModelResult<ModelStream>> {
        self.inner.stream(request, cancellation)
    }
}

fn freeform_tools(requests: &[ModelRequest]) -> Vec<bool> {
    requests
        .iter()
        .map(|request| {
            request
                .tools
                .iter()
                .any(|tool| matches!(tool, hanafubuki_agent_tool_contracts::ToolSpec::Freeform(_)))
        })
        .collect()
}

#[tokio::test]
async fn a_configured_function_encoding_plans_no_freeform_tool_at_the_first_request() {
    let model = ResponsesScriptedModel::new([deterministic_assistant_events("done")]);
    let tools = FakeTools::new([]).await;
    let _freeform = mount_freeform_tool(&tools).await;
    let service = AgentService::new(Arc::new(model.clone()), tools.registries());
    let mut session_config = config();
    session_config.configured_facts.tool_encoding =
        Some(hanafubuki_agent_model_api::ModelToolEncoding::Functions);
    let session = service.create_session(session_config).unwrap();

    service
        .start_turn(session.id, "patch it".to_string())
        .await
        .unwrap();

    let requests = model.requests();
    assert_eq!(requests.len(), 1, "the first request is already narrowed");
    assert_eq!(
        freeform_tools(&requests),
        vec![false],
        "a configured \"functions\" spares the refused request that would teach it"
    );
    assert!(
        requests[0].tools.iter().any(|tool| tool
            .name()
            .is_some_and(|name| name.flattened_alias() == FREEFORM_TOOL)),
        "the freeform tool is still offered, as its JSON function"
    );
}

#[tokio::test]
async fn a_native_route_still_plans_its_freeform_tool() {
    let model = ResponsesScriptedModel::new([deterministic_assistant_events("done")]);
    let tools = FakeTools::new([]).await;
    let _freeform = mount_freeform_tool(&tools).await;
    let service = AgentService::new(Arc::new(model.clone()), tools.registries());
    let session = service.create_session(config()).unwrap();

    service
        .start_turn(session.id, "patch it".to_string())
        .await
        .unwrap();

    assert_eq!(freeform_tools(&model.requests()), vec![true]);
}

/// A gateway whose decoder takes function tools alone refuses the freeform
/// tool, and the record of it is what the next step plans from: the turn
/// recovers instead of ending.
#[tokio::test]
async fn a_refused_freeform_tool_is_replanned_as_functions_and_the_turn_recovers() {
    let model = ResponsesScriptedModel::new([
        vec![Err(ModelError::UnsupportedToolEncoding {
            status: Some(400),
            code: Some("400".into()),
            message: "tools[1].type: unknown variant `custom`, expected `function`".into(),
            request_id: None,
        })],
        deterministic_assistant_events("recovered"),
    ]);
    let tools = FakeTools::new([]).await;
    let _freeform = mount_freeform_tool(&tools).await;
    let service = AgentService::new(Arc::new(model.clone()), tools.registries());
    let session = service.create_session(config()).unwrap();

    let outcome = service
        .start_turn(session.id, "patch it".to_string())
        .await
        .unwrap();

    assert_eq!(outcome.final_answer, "recovered");
    let requests = model.requests();
    assert_eq!(requests.len(), 2, "the step is retried once");
    assert_eq!(freeform_tools(&requests), vec![true, false]);
    assert!(
        requests[1].tools.iter().any(|tool| tool
            .name()
            .is_some_and(|name| name.flattened_alias() == FREEFORM_TOOL)),
        "the tool is still offered, as its JSON function"
    );
}

/// The same narrowing once the history already holds freeform calls: the
/// gateway refuses the replayed `custom_tool_call` items, which names no
/// tool, and the turn still recovers.
#[tokio::test]
async fn a_refused_history_item_kind_replans_as_functions_and_the_turn_recovers() {
    let model = ResponsesScriptedModel::new([
        vec![Err(ModelError::UnsupportedToolEncoding {
            status: Some(400),
            code: Some("400".into()),
            message: "input[254]: unknown variant `custom_tool_call`, expected one of \
                      `message`, `function_call`, `function_call_output`, `reasoning`, \
                      `item_reference`"
                .into(),
            request_id: None,
        })],
        deterministic_assistant_events("recovered"),
    ]);
    let tools = FakeTools::new([]).await;
    let _freeform = mount_freeform_tool(&tools).await;
    let service = AgentService::new(Arc::new(model.clone()), tools.registries());
    let session = service.create_session(config()).unwrap();

    let outcome = service
        .start_turn(session.id, "patch it".to_string())
        .await
        .unwrap();

    assert_eq!(outcome.final_answer, "recovered");
    let requests = model.requests();
    assert_eq!(requests.len(), 2);
    assert_eq!(freeform_tools(&requests), vec![true, false]);
}
