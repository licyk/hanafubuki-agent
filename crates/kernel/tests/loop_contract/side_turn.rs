use super::*;

#[derive(Clone, Default)]
struct CacheModel {
    calls: Arc<Mutex<Vec<ModelRequest>>>,
    supported: bool,
    reports_cache: bool,
    returns_tool: bool,
}

impl ModelPort for CacheModel {
    fn supports_cached_side_turn(&self) -> bool {
        self.supported
    }
    fn route_key(&self, model: &str) -> Option<hanafubuki_agent_model_api::ModelRouteKey> {
        Some(hanafubuki_agent_model_api::ModelRouteKey::new(
            hanafubuki_agent_model_api::ModelApiProtocol::Responses,
            &hanafubuki_agent_model_api::ModelEndpoint::parse("https://side.test/v1").unwrap(),
            model,
        ))
    }
    fn stream(
        &self,
        request: ModelRequest,
        _cancellation: CancellationToken,
    ) -> ModelFuture<'_, ModelResult<ModelStream>> {
        let mut calls = self.calls.lock().unwrap();
        calls.push(request);
        let mut events = if calls.len() == 1 {
            deterministic_assistant_events("Finished")
        } else if self.returns_tool {
            deterministic_tool_call_events()
        } else {
            deterministic_assistant_events("Please continue")
        };
        if let Some(Ok(ModelEvent::ResponseCompleted { usage, .. })) = events.last_mut() {
            *usage = Some(ModelUsage {
                input_tokens: 70,
                output_tokens: 5,
                cache_read_tokens: self.reports_cache.then_some(50),
                cache_write_tokens: None,
            });
        }
        Box::pin(async move { Ok(Box::new(Events(events.into())) as ModelStream) })
    }
}

struct Events(VecDeque<ModelResult<ModelEvent>>);
impl ModelEventStream for Events {
    fn next(&mut self) -> ModelFuture<'_, Option<ModelResult<ModelEvent>>> {
        Box::pin(async move { self.0.pop_front() })
    }
}

async fn completed(model: CacheModel, user: bool) -> (AgentService, AgentSessionId) {
    let service = AgentService::new(Arc::new(model), FakeTools::new([]).await.registries());
    let session = service.create_session(config()).unwrap();
    let mut input = AgentTurnInput::from("Please finish");
    if user {
        input.origin = hanafubuki_agent_kernel::AgentTurnOrigin::User;
    }
    service.start_turn(session.id, input).await.unwrap();
    (service, session.id)
}

async fn predict(service: &AgentService, id: AgentSessionId) -> Option<String> {
    let snapshot = service.snapshot(id).unwrap();
    let turn = snapshot.turn.unwrap();
    service
        .sample_cached_side_turn(
            id,
            turn.id,
            turn.generation,
            "Next message?".into(),
            16_384,
            CancellationToken::default(),
        )
        .await
        .unwrap()
}

#[tokio::test]
async fn prediction_reuses_prefix_disables_tools_and_charges_only_cumulative_usage() {
    let model = CacheModel {
        supported: true,
        reports_cache: true,
        ..Default::default()
    };
    let (service, id) = completed(model.clone(), true).await;
    let before = service.snapshot(id).unwrap().usage.unwrap();
    let history = service.test_model_context(id).unwrap();
    assert_eq!(
        predict(&service, id).await.as_deref(),
        Some("Please continue")
    );
    assert_eq!(predict(&service, id).await, None);
    let calls = model.calls.lock().unwrap();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[1].instructions, calls[0].instructions);
    assert_eq!(calls[1].tools, calls[0].tools);
    assert_eq!(calls[1].reasoning, calls[0].reasoning);
    assert_eq!(
        calls[1].tool_choice,
        hanafubuki_agent_model_api::ModelToolChoice::None
    );
    assert_eq!(&calls[1].input[..calls[0].input.len()], &calls[0].input);
    assert!(
        matches!(&calls[1].input[calls[0].input.len()], ModelInputItem::AssistantMessage { text, .. } if text == "Finished")
    );
    assert_eq!(
        calls[1].input.last(),
        Some(&ModelInputItem::user_text("Next message?"))
    );
    assert_eq!(service.test_model_context(id).unwrap(), history);
    let after = service.snapshot(id).unwrap().usage.unwrap();
    assert_eq!(
        after.cumulative_input_tokens,
        before.cumulative_input_tokens + 70
    );
    assert_eq!(
        after.cumulative_output_tokens,
        before.cumulative_output_tokens + 5
    );
    assert_eq!(
        after.cumulative_cache_read_tokens,
        before.cumulative_cache_read_tokens + 50
    );
    assert_eq!(
        after.last_response_input_tokens,
        before.last_response_input_tokens
    );
    assert_eq!(
        after.context_consumed_tokens,
        before.context_consumed_tokens
    );
}

#[tokio::test]
async fn unsupported_unknown_and_programmatic_turns_make_no_side_request() {
    for (supported, reports_cache, user) in [
        (false, true, true),
        (true, false, true),
        (true, true, false),
    ] {
        let model = CacheModel {
            supported,
            reports_cache,
            ..Default::default()
        };
        let (service, id) = completed(model.clone(), user).await;
        assert_eq!(predict(&service, id).await, None);
        assert_eq!(model.calls.lock().unwrap().len(), 1);
    }
}

#[tokio::test]
async fn tool_response_is_discarded_without_executing_or_changing_history() {
    let model = CacheModel {
        supported: true,
        reports_cache: true,
        returns_tool: true,
        ..Default::default()
    };
    let (service, id) = completed(model.clone(), true).await;
    let history = service.test_model_context(id).unwrap();
    assert_eq!(predict(&service, id).await, None);
    assert_eq!(model.calls.lock().unwrap().len(), 2);
    assert_eq!(service.test_model_context(id).unwrap(), history);
}
