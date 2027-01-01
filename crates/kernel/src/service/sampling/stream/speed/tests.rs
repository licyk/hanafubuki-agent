use super::*;
use hanafubuki_agent_model_api::{ModelReasoningTextKind, ModelToolCall};
use std::time::Duration;

fn tool_item(arguments: &str) -> ModelOutputItem {
    ModelOutputItem::ToolCall {
        call: ModelToolCall {
            item_id: "tool-1".into(),
            call_id: "call-1".into(),
            namespace: None,
            name: "write_file".into(),
            arguments: serde_json::Value::String(arguments.to_owned()),
            argument_error: None,
        },
    }
}

#[test]
fn thinking_starts_the_clock_and_provider_usage_wins() {
    let start = Instant::now();
    let mut clock = GenerationSpeed::start();
    clock.started = Some(start);
    clock.observe(
        &ModelEvent::OutputItemAdded {
            item: tool_item(""),
        },
        start + Duration::from_millis(300),
    );
    clock.observe(
        &ModelEvent::ReasoningDelta {
            item_id: "r".into(),
            kind: ModelReasoningTextKind::Raw,
            index: 0,
            delta: "think".into(),
        },
        start + Duration::from_millis(300),
    );
    clock.observe(
        &ModelEvent::ToolArgumentsDelta {
            item_id: "tool-1".into(),
            delta: "{\"path\":".into(),
        },
        start + Duration::from_millis(350),
    );
    clock.observe(
        &ModelEvent::OutputItemCompleted {
            item: tool_item("{\"path\":\"a.rs\"}"),
        },
        start + Duration::from_millis(400),
    );
    clock.observe(
        &ModelEvent::ResponseCompleted {
            response_id: "r1".into(),
            usage: None,
            end_turn: None,
        },
        start + Duration::from_millis(650),
    );
    // Only streamed argument deltas count (not repeated by the completed item):
    // "think" (5) + argument delta (8) + tool name "write_file" (10) = 23 bytes.
    let estimated = clock.measured(None, 4.0).1.unwrap();
    assert_eq!(estimated, 6);
    let usage = ModelUsage {
        input_tokens: 10,
        output_tokens: 42,
        ..Default::default()
    };
    assert_eq!(clock.measured(Some(usage), 4.0), (Some(350), Some(42)));
}

#[test]
fn a_tool_call_without_argument_deltas_starts_the_clock_at_its_item() {
    let start = Instant::now();
    let mut clock = GenerationSpeed::start();
    clock.started = Some(start);
    clock.observe(
        &ModelEvent::OutputItemAdded {
            item: tool_item(""),
        },
        start + Duration::from_millis(200),
    );
    clock.observe(
        &ModelEvent::OutputItemCompleted {
            item: tool_item("{\"cmd\":\"cargo test --workspace\"}"),
        },
        start + Duration::from_millis(600),
    );
    clock.observe(
        &ModelEvent::ResponseCompleted {
            response_id: "r1".into(),
            usage: None,
            end_turn: Some(false),
        },
        start + Duration::from_millis(900),
    );
    // 700ms of generation after the tool item started, excluding 200ms TTFT.
    let (millis, tokens) = clock.measured(None, 4.0);
    assert_eq!(millis, Some(700));
    assert!(tokens.is_some_and(|t| t > 5), "{tokens:?}");
}

#[test]
fn nothing_generated_or_zero_time_reports_no_speed() {
    let start = Instant::now();
    let mut clock = GenerationSpeed::start();
    clock.started = Some(start);
    clock.observe(
        &ModelEvent::ResponseCompleted {
            response_id: "r1".into(),
            usage: Some(ModelUsage {
                input_tokens: 5,
                output_tokens: 0,
                ..Default::default()
            }),
            end_turn: Some(true),
        },
        start + Duration::from_secs(2),
    );
    assert_eq!(clock.measured(None, 4.0), (None, None));
}
