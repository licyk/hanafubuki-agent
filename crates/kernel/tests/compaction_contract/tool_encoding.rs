//! A compaction sends the tools of the step it compacts for, so a gateway
//! that decodes no freeform tool refuses it as it refuses the step: the
//! route learns the kinds it takes, and the same request is encoded again
//! without them.

use super::*;

/// A scripted model over the Responses protocol, whose decoder takes
/// freeform tools until a refusal teaches it otherwise.
#[derive(Clone)]
struct NarrowingModel {
    inner: ScriptedModel,
}

impl NarrowingModel {
    fn new(responses: impl IntoIterator<Item = ScriptedResponse>) -> Self {
        Self {
            inner: ScriptedModel::new(responses),
        }
    }

    fn requests(&self) -> Vec<ModelRequest> {
        self.inner.requests()
    }
}

impl ModelPort for NarrowingModel {
    fn tool_capabilities(&self) -> hanafubuki_agent_tool_contracts::ToolProviderCapabilities {
        hanafubuki_agent_model_api::ModelApiProtocol::Responses.tool_capabilities()
    }

    fn route_key(&self, model: &str) -> Option<hanafubuki_agent_model_api::ModelRouteKey> {
        Some(hanafubuki_agent_model_api::ModelRouteKey::new(
            hanafubuki_agent_model_api::ModelApiProtocol::Responses,
            &hanafubuki_agent_model_api::ModelEndpoint::parse("https://compact.test/v1").unwrap(),
            model,
        ))
    }

    fn stream(
        &self,
        request: ModelRequest,
        cancellation: CancellationToken,
    ) -> ModelFuture<'_, ModelResult<ModelStream>> {
        ModelPort::stream(&self.inner, request, cancellation)
    }
}

fn freeform_tools(request: &ModelRequest) -> bool {
    request
        .tools
        .iter()
        .any(|tool| matches!(tool, hanafubuki_agent_tool_contracts::ToolSpec::Freeform(_)))
}

#[tokio::test]
async fn a_refused_compaction_is_reencoded_with_function_tools_and_retried_once() {
    let model = NarrowingModel::new([
        response("first", "first answer", 10),
        // The compaction's first request is refused for the tool kinds it
        // sends; the second is the one that answers.
        ScriptedResponse::Events(vec![Err(ModelError::UnsupportedToolEncoding {
            status: Some(400),
            code: Some("400".into()),
            message: "tools[1].type: unknown variant `custom`, expected `function`".into(),
            request_id: None,
        })]),
        response("compact", "the work was summarized", 10),
    ]);
    let tools = FakeTools::new([]).await;
    let _freeform = crate::support::freeform_tool::mount_freeform_tool(&tools).await;
    let service = AgentService::new(Arc::new(model.clone()), tools.registries());
    let mut session_config = config();
    session_config.provider_protocol = hanafubuki_agent_model_api::ModelApiProtocol::Responses;
    let session = service.create_session(session_config).unwrap();
    service
        .start_turn(session.id, "patch it".to_string())
        .await
        .unwrap();
    let before = service.snapshot(session.id).unwrap();

    service
        .compact_session(session.id, before.generation, before.revision)
        .await
        .unwrap();

    let requests = model.requests();
    assert_eq!(requests.len(), 3, "the turn, the refusal, the retry");
    assert_eq!(
        [freeform_tools(&requests[0]), freeform_tools(&requests[1])],
        [true, true],
        "the turn and its first compaction plan the protocol's tools"
    );
    assert!(
        !freeform_tools(&requests[2]),
        "the retried compaction sends function tools alone"
    );
    assert!(
        requests[1].input == requests[2].input,
        "the retry is the same request, encoded differently"
    );
}
