use super::*;

type Script = VecDeque<(Duration, ModelResult<ModelEvent>)>;

struct TimedStream {
    steps: Script,
}

impl ModelEventStream for TimedStream {
    fn next(&mut self) -> ModelFuture<'_, Option<ModelResult<ModelEvent>>> {
        Box::pin(async move {
            let (wait, event) = self.steps.pop_front()?;
            tokio::time::sleep(wait).await;
            Some(event)
        })
    }
}

struct TimedModel {
    scripts: std::sync::Mutex<Vec<Script>>,
}

impl ModelPort for TimedModel {
    fn stream(
        &self,
        _request: ModelRequest,
        _cancellation: CancellationToken,
    ) -> ModelFuture<'_, ModelResult<ModelStream>> {
        let steps = self.scripts.lock().unwrap().remove(0);
        Box::pin(async move { Ok(Box::new(TimedStream { steps }) as ModelStream) })
    }
}

struct CollectSink(Mutex<Vec<AgentEvent>>);

impl AgentEventSink for CollectSink {
    fn emit(&self, event: AgentEvent) {
        self.0.lock().unwrap().push(event);
    }
}

fn tool_delta(id: &str, delta: &str) -> ModelResult<ModelEvent> {
    Ok(ModelEvent::ToolArgumentsDelta {
        item_id: id.into(),
        delta: delta.into(),
    })
}

fn completed(
    response_id: &str,
    usage: Option<ModelUsage>,
    end_turn: bool,
) -> ModelResult<ModelEvent> {
    Ok(ModelEvent::ResponseCompleted {
        response_id: response_id.into(),
        usage,
        end_turn: Some(end_turn),
    })
}

#[tokio::test]
async fn a_tool_only_responses_speed_counts_arguments_and_excludes_tool_execution() {
    let response_id = "resp-tool".to_string();
    let item_id = "item-tool".to_string();
    let call = |args: serde_json::Value| ModelToolCall {
        item_id: item_id.clone(),
        call_id: "call-tool".into(),
        namespace: None,
        name: "list_instances".into(),
        arguments: args,
        argument_error: None,
    };
    let first = VecDeque::from([
        (
            Duration::ZERO,
            Ok(ModelEvent::ResponseStarted {
                response_id: response_id.clone(),
                metadata: ModelResponseMetadata::default(),
            }),
        ),
        // TTFT: 250ms of provider thinking before the first tool argument arrives.
        (Duration::from_millis(250), tool_delta(&item_id, "{\"a\":")),
        (Duration::from_millis(80), tool_delta(&item_id, "1}")),
        (
            Duration::ZERO,
            Ok(ModelEvent::OutputItemCompleted {
                item: ModelOutputItem::ToolCall {
                    call: call(json!({"a": 1})),
                },
            }),
        ),
        (
            Duration::from_millis(80),
            completed(
                &response_id,
                Some(ModelUsage {
                    input_tokens: 10,
                    output_tokens: 250,
                    ..Default::default()
                }),
                false,
            ),
        ),
    ]);
    let second = VecDeque::from([
        (
            Duration::from_millis(50),
            Ok(ModelEvent::ResponseStarted {
                response_id: "resp-final".into(),
                metadata: ModelResponseMetadata::default(),
            }),
        ),
        (
            Duration::from_millis(50),
            Ok(ModelEvent::OutputItemAdded {
                item: ModelOutputItem::AssistantMessage {
                    item_id: "text-1".into(),
                    phase: Some(ModelMessagePhase::FinalAnswer),
                    text: String::new(),
                },
            }),
        ),
        (
            Duration::from_millis(20),
            Ok(ModelEvent::AssistantTextDelta {
                item_id: "text-1".into(),
                delta: "done".into(),
            }),
        ),
        (
            Duration::from_millis(40),
            Ok(ModelEvent::OutputItemCompleted {
                item: ModelOutputItem::AssistantMessage {
                    item_id: "text-1".into(),
                    phase: Some(ModelMessagePhase::FinalAnswer),
                    text: "done".into(),
                },
            }),
        ),
        (Duration::ZERO, completed("resp-final", None, true)),
    ]);
    let model = TimedModel {
        scripts: std::sync::Mutex::new(vec![first, second]),
    };
    let tools = FakeTools::new([FakeRegisteredExchange::success(
        "list_instances",
        json!({"a": 1}),
        json!({"ok": true}),
    )])
    .await;
    let service = AgentService::new(Arc::new(model), tools.registries());
    let session = service.create_session(config()).unwrap();
    let sink = Arc::new(CollectSink(Mutex::new(Vec::new())));
    let outcome = service
        .start_turn_with_sink(session.id, "run", sink.clone())
        .await
        .unwrap();
    assert_eq!(outcome.final_answer, "done");

    let events = sink.0.lock().unwrap();
    let speed_commits: Vec<_> = events
        .iter()
        .filter_map(|event| match &event.kind {
            AgentEventKind::HistoryCommitted {
                generation_millis: Some(ms),
                response_output_tokens: Some(tokens),
                ..
            } => Some((*ms, *tokens)),
            _ => None,
        })
        .collect();
    // The 250ms TTFT is excluded: only the ~160ms from the first argument to the end of stream counts.
    assert!(
        speed_commits
            .iter()
            .any(|(ms, tokens)| { *tokens == 250 && (120..=350).contains(ms) }),
        "{speed_commits:?}"
    );
    // The text-only second response without usage estimates its tokens and excludes its TTFT.
    assert_eq!(speed_commits.len(), 2, "{speed_commits:?}");
    assert!(
        (30..=160).contains(&speed_commits[1].0),
        "{speed_commits:?}"
    );
    assert!(speed_commits[1].1 > 0);
}
