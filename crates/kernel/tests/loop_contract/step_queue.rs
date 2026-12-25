//! The step's call queue: at most the turn budget's
//! `maximumToolCallsPerStep` calls run at once, the rest wait in the step
//! and start as earlier calls finish, so a larger batch drains instead of
//! failing the turn. The queue is per session: two sessions each run their
//! own budget.

use super::*;

/// A response returning `count` read calls, `call-0` through `call-N`.
fn batch_events(count: usize) -> Vec<ModelResult<ModelEvent>> {
    let calls = (0..count)
        .map(|index| {
            (
                format!("call-{index}").leak() as &str,
                "list_instances",
                json!({}),
            )
        })
        .collect::<Vec<_>>();
    calls_events(&calls)
}

fn queued_service(
    model: ScriptedEventModel,
    tools: &FakeTools,
    calls_per_step: usize,
) -> (Arc<AgentService>, AgentSessionRuntimeSnapshot) {
    let service = AgentService::new(Arc::new(model), tools.registries());
    let session = service.create_session(config()).unwrap();
    service
        .set_session_turn_budget_policy(
            session.id,
            AgentTurnBudgetPolicy {
                maximum_tool_calls_per_step: calls_per_step,
                ..AgentTurnBudgetPolicy::default()
            },
        )
        .unwrap();
    (Arc::new(service), session)
}

use hanafubuki_agent_approval::PermissionRequirement;
use hanafubuki_agent_contracts::{
    AgentActivityAction, AgentMemoryContextEffect, AgentToolError, AgentToolHandler,
    ToolDescriptor, ToolEffect, ToolFuture, ToolInvocation, ToolRegistry, ToolResult,
};
use hanafubuki_agent_kernel::trajectory::RowStatus;
use hanafubuki_agent_tool_contracts::{ToolExecutionClass, ToolExposure, ToolName};
use std::sync::atomic::{AtomicBool, Ordering};

fn live_calls(service: &AgentService, session_id: AgentSessionId) -> Vec<(String, RowStatus)> {
    service
        .trajectory_state(session_id)
        .unwrap()
        .1
        .map(|live| {
            live.calls
                .iter()
                .map(|call| (call.call_id.clone(), call.status))
                .collect()
        })
        .unwrap_or_default()
}

fn committed_outputs(service: &AgentService, session_id: AgentSessionId) -> Vec<String> {
    test_session_view(service, session_id)
        .unwrap()
        .model_context
        .into_iter()
        .filter_map(|item| match item {
            ConversationItem::ToolOutput { call_id, .. } => Some(call_id),
            _ => None,
        })
        .collect()
}

/// A read fixture whose first call waits on `release` and tells the test
/// it started through `started`; the rest finish at once.
struct GatedFirstTool {
    descriptor: ToolDescriptor,
    started: Arc<AtomicBool>,
    release: Arc<tokio::sync::Notify>,
}

impl AgentToolHandler for GatedFirstTool {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    fn permission<'a>(
        &'a self,
        _invocation: &'a ToolInvocation,
    ) -> ToolFuture<'a, Result<PermissionRequirement<ApprovalAction>, AgentToolError>> {
        Box::pin(async { Ok(PermissionRequirement::NotRequired) })
    }

    fn invoke(
        &self,
        invocation: ToolInvocation,
        _approval: Option<AuthorizedAction>,
    ) -> ToolFuture<'_, Result<ToolResult, AgentToolError>> {
        Box::pin(async move {
            let first = invocation.arguments["first"] == true;
            if first {
                self.started.store(true, Ordering::Release);
                self.release.notified().await;
            }
            Ok(ToolResult::success(json!({ "first": first })))
        })
    }
}

impl GatedFirstTool {
    fn handler(
        started: Arc<AtomicBool>,
        release: Arc<tokio::sync::Notify>,
    ) -> Arc<dyn AgentToolHandler> {
        Arc::new(Self {
            descriptor: ToolDescriptor {
                name: ToolName::parse("gated_read").unwrap(),
                description: "gated read fixture".to_string(),
                input_schema: json!({
                    "type": "object",
                    "properties": { "first": { "type": "boolean" } }
                }),
                exposure: ToolExposure::Direct,
                execution_class: ToolExecutionClass::ConcurrentRead,
                effect: ToolEffect::ReadOnly,
                action: AgentActivityAction::USE_TOOL,
                memory_effect: AgentMemoryContextEffect::None,
                timeout: None,
            },
            started,
            release,
        })
    }
}

/// A step with more calls than `maximumToolCallsPerStep` runs the first
/// batch, starts each queued call when one completes, and drains every
/// call into history in order.
#[tokio::test]
async fn calls_beyond_the_step_budget_queue_and_drain_in_order() {
    const COUNT: usize = 6;
    const BUDGET: usize = 2;
    let model = ScriptedEventModel::new([
        batch_events(COUNT),
        deterministic_assistant_events("drained"),
    ]);
    let tools = FakeTools::new((0..COUNT).map(|index| {
        FakeRegisteredExchange::success(
            "list_instances",
            json!({}),
            json!({ "instances": [index] }),
        )
    }))
    .await
    .with_invoke_gate(Arc::new(Barrier::new(2)), Arc::new(Barrier::new(2)));
    let (service, session) = queued_service(model, &tools, BUDGET);

    let outcome = service
        .start_turn(session.id, "batch".to_string())
        .await
        .unwrap();
    assert_eq!(outcome.final_answer, "drained");
    assert_eq!(tools.calls().len(), COUNT);
    assert_eq!(
        committed_outputs(&service, session.id),
        (0..COUNT)
            .map(|index| format!("call-{index}"))
            .collect::<Vec<_>>()
    );
}

/// A step over its budget holds the queued calls back: with a budget of 2
/// and 4 calls, the last two stay unstarted while the first call waits,
/// and every call commits once the step drains.
#[tokio::test]
async fn queued_calls_start_only_when_the_running_ones_finish() {
    let started = Arc::new(AtomicBool::new(false));
    let release = Arc::new(tokio::sync::Notify::new());
    let tools = FakeTools::new([]).await;
    tools
        .mount(&registering::<ToolRegistry>(
            "gated-tools",
            vec![GatedFirstTool::handler(started.clone(), release.clone())],
        ))
        .await;
    let model = ScriptedEventModel::new([
        calls_events(&[
            ("call-0", "gated_read", json!({ "first": true })),
            ("call-1", "gated_read", json!({})),
            ("call-2", "gated_read", json!({})),
            ("call-3", "gated_read", json!({})),
        ]),
        deterministic_assistant_events("drained"),
    ]);
    let (service, session) = queued_service(model, &tools, 2);

    let turn = tokio::spawn({
        let service = service.clone();
        async move { service.start_turn(session.id, "batch".to_string()).await }
    });

    // The first call is running; the queued calls have not started.
    let began = tokio::time::timeout(Duration::from_secs(5), async {
        while !started.load(Ordering::Acquire) {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await;
    assert!(began.is_ok(), "the first call never started");
    let calls = live_calls(&service, session.id);
    assert_eq!(calls.len(), 4);
    let running = calls
        .iter()
        .filter(|(_, status)| status == &RowStatus::Running)
        .map(|(call_id, _)| call_id.clone())
        .collect::<Vec<_>>();
    assert_eq!(running, vec!["call-0".to_string()]);
    let completed = calls
        .iter()
        .filter(|(_, status)| status == &RowStatus::Completed)
        .map(|(call_id, _)| call_id.clone())
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(
        completed,
        (1..4)
            .map(|index| format!("call-{index}"))
            .collect::<std::collections::BTreeSet<_>>()
    );

    release.notify_one();
    let outcome = tokio::time::timeout(Duration::from_secs(5), turn)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(outcome.final_answer, "drained");
    assert_eq!(
        committed_outputs(&service, session.id),
        (0..4)
            .map(|index| format!("call-{index}"))
            .collect::<Vec<_>>()
    );
}
