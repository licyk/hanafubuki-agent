//! Dynamic tool lifecycle (`beforeToolUse`, `afterToolUse`) and continuation
//! (`continuation`) hooks for v2 HTTP/WS extensions.

use std::sync::Arc;

use hanafubuki_agent_contracts::{
    AgentContinuationContext, AgentContinuationHook, AgentContinuationHookDecision,
    AgentContinuationHookError, AgentContinuationHookFailurePolicy, AgentContinuationHookFuture,
    AgentContinuationHookGeneration, AgentContinuationHookId, AgentContinuationHookProviderId,
    AgentContinuationHookRegistration, CancellationToken, ContinuationHookRegistry,
    PostToolUseDecision, PostToolUseFuture, PreToolUseDecision, PreToolUseFuture, Register,
    ToolLifecycleCall, ToolLifecycleHook, ToolLifecycleHookError, ToolLifecycleHookRegistration,
    ToolLifecycleHookRegistry, ToolLifecyclePhase,
};
use hanafubuki_agent_tool_contracts::ToolOutput;
use kardia_core::Context;
use serde_json::{json, Value};

use super::DynamicHub;

const DYNAMIC_HOOK_PRIORITY: i32 = 210;

pub(super) fn register(ctx: &Context, hub: Arc<DynamicHub>) -> Result<(), String> {
    let provider_id = AgentContinuationHookProviderId::parse("plugin.extensions.v2".to_string())
        .map_err(|e| e.to_string())?;
    let tool_id =
        AgentContinuationHookId::parse("tool-use".to_string()).map_err(|e| e.to_string())?;
    let cont_id =
        AgentContinuationHookId::parse("continuation".to_string()).map_err(|e| e.to_string())?;
    let router = Arc::new(DynamicHookRouter { hub });

    ctx.get::<ToolLifecycleHookRegistry>()
        .map_err(|e| e.to_string())?
        .register(ToolLifecycleHookRegistration {
            provider_id: provider_id.clone(),
            hook_id: tool_id,
            generation: AgentContinuationHookGeneration([1; 32]),
            priority: DYNAMIC_HOOK_PRIORITY,
            hook: router.clone(),
        })
        .map_err(|e| e.to_string())?;

    ctx.get::<ContinuationHookRegistry>()
        .map_err(|e| e.to_string())?
        .register(AgentContinuationHookRegistration {
            provider_id,
            hook_id: cont_id,
            generation: AgentContinuationHookGeneration([1; 32]),
            priority: DYNAMIC_HOOK_PRIORITY,
            failure_policy: AgentContinuationHookFailurePolicy::Ignore,
            hook: router,
        })
        .map_err(|e| e.to_string())?;

    Ok(())
}

struct DynamicHookRouter {
    hub: Arc<DynamicHub>,
}

fn call_payload(call: &ToolLifecycleCall) -> Value {
    json!({
        "sessionId": call.session_id.value(),
        "turnId": call.turn_id.value(),
        "callId": call.call_id,
        "toolName": call.tool_name,
        "arguments": call.arguments,
    })
}

impl ToolLifecycleHook for DynamicHookRouter {
    fn applies(&self, phase: ToolLifecyclePhase, _call: &ToolLifecycleCall) -> bool {
        self.hub
            .active_snapshots()
            .into_iter()
            .any(|(_, snap)| match phase {
                ToolLifecyclePhase::PreToolUse => snap.hooks.before_tool_use,
                ToolLifecyclePhase::PostToolUse => snap.hooks.after_tool_use,
            })
    }

    fn before_tool_use<'a>(
        &'a self,
        call: ToolLifecycleCall,
        cancellation: CancellationToken,
    ) -> PreToolUseFuture<'a> {
        Box::pin(async move {
            let body = json!({ "call": call_payload(&call) });
            for (owner, snap) in self.hub.active_snapshots() {
                if !snap.hooks.before_tool_use {
                    continue;
                }
                if cancellation.is_cancelled() {
                    return Err(ToolLifecycleHookError::Cancelled);
                }
                let Some(client) = self.hub.client(&owner) else {
                    continue;
                };
                let timeout = self.hub.call_timeout();
                let res = tokio::select! {
                    ans = client.post_json("/v2/hook/before-tool", &body, timeout) => ans,
                    () = super::wait_cancelled(&cancellation) => {
                        return Err(ToolLifecycleHookError::Cancelled);
                    }
                };
                match res {
                    Ok(answer) => {
                        if let Some(reason) = deny_reason(&answer) {
                            return Ok(PreToolUseDecision::Deny { reason });
                        }
                    }
                    Err(error) => {
                        log::warn!("extension {owner} beforeToolUse hook failed: {error}");
                    }
                }
            }
            Ok(PreToolUseDecision::Allow)
        })
    }

    fn after_tool_use<'a>(
        &'a self,
        call: ToolLifecycleCall,
        output: ToolOutput,
        cancellation: CancellationToken,
    ) -> PostToolUseFuture<'a> {
        Box::pin(async move {
            let body = json!({
                "call": call_payload(&call),
                "output": serde_json::to_value(&output).unwrap_or_default(),
            });
            let mut fragments = Vec::new();
            for (owner, snap) in self.hub.active_snapshots() {
                if !snap.hooks.after_tool_use {
                    continue;
                }
                if cancellation.is_cancelled() {
                    return Err(ToolLifecycleHookError::Cancelled);
                }
                let Some(client) = self.hub.client(&owner) else {
                    continue;
                };
                let timeout = self.hub.call_timeout();
                let res = tokio::select! {
                    ans = client.post_json("/v2/hook/after-tool", &body, timeout) => ans,
                    () = super::wait_cancelled(&cancellation) => {
                        return Err(ToolLifecycleHookError::Cancelled);
                    }
                };
                match res {
                    Ok(answer) => {
                        if let Some(list) = string_list(&answer, "context") {
                            fragments.extend(list);
                        }
                    }
                    Err(error) => {
                        log::warn!("extension {owner} afterToolUse hook failed: {error}");
                    }
                }
            }
            if fragments.is_empty() {
                Ok(PostToolUseDecision::Pass)
            } else {
                Ok(PostToolUseDecision::AddContext { fragments })
            }
        })
    }
}

impl AgentContinuationHook for DynamicHookRouter {
    fn applies(&self, _context: &AgentContinuationContext) -> bool {
        self.hub
            .active_snapshots()
            .into_iter()
            .any(|(_, snap)| snap.hooks.continuation)
    }

    fn evaluate<'a>(
        &'a self,
        context: AgentContinuationContext,
        cancellation: CancellationToken,
    ) -> AgentContinuationHookFuture<'a> {
        Box::pin(async move {
            let body = json!({
                "sessionId": context.session_id.value(),
                "turnId": context.turn_id.value(),
                "samplingStep": context.sampling_step,
                "candidateFinalAnswer": context.candidate_final_answer,
            });
            for (owner, snap) in self.hub.active_snapshots() {
                if !snap.hooks.continuation {
                    continue;
                }
                if cancellation.is_cancelled() {
                    return Err(AgentContinuationHookError::Cancelled);
                }
                let Some(client) = self.hub.client(&owner) else {
                    continue;
                };
                let timeout = self.hub.call_timeout();
                let res = tokio::select! {
                    ans = client.post_json("/v2/hook/continuation", &body, timeout) => ans,
                    () = super::wait_cancelled(&cancellation) => {
                        return Err(AgentContinuationHookError::Cancelled);
                    }
                };
                match res {
                    Ok(answer) => match continuation_decision(&answer) {
                        AgentContinuationHookDecision::Pass => {}
                        other => return Ok(other),
                    },
                    Err(error) => {
                        log::warn!("extension {owner} continuation hook failed: {error}");
                    }
                }
            }
            Ok(AgentContinuationHookDecision::Pass)
        })
    }
}

fn deny_reason(answer: &Value) -> Option<String> {
    if let Some(reason) = answer.get("deny").and_then(Value::as_str) {
        return Some(reason.to_string());
    }
    if answer.get("decision").and_then(Value::as_str) == Some("deny") {
        let reason = answer
            .get("reason")
            .and_then(Value::as_str)
            .unwrap_or("denied by extension");
        return Some(reason.to_string());
    }
    None
}

fn continuation_decision(answer: &Value) -> AgentContinuationHookDecision {
    if answer.is_null() {
        return AgentContinuationHookDecision::Pass;
    }
    if let Some(s) = answer.as_str() {
        return match s {
            "stop" => AgentContinuationHookDecision::Stop,
            _ => AgentContinuationHookDecision::Pass,
        };
    }
    if let Some(decision) = answer.get("decision").and_then(Value::as_str) {
        match decision {
            "stop" => return AgentContinuationHookDecision::Stop,
            "continue" => {
                if let Some(fragments) =
                    string_list(answer, "fragments").or_else(|| string_list(answer, "continue"))
                {
                    return AgentContinuationHookDecision::Continue { fragments };
                }
            }
            _ => return AgentContinuationHookDecision::Pass,
        }
    }
    if let Some(fragments) = string_list(answer, "continue") {
        return AgentContinuationHookDecision::Continue { fragments };
    }
    AgentContinuationHookDecision::Pass
}

fn string_list(value: &Value, key: &str) -> Option<Vec<String>> {
    value
        .get(key)?
        .as_array()?
        .iter()
        .map(|item| item.as_str().map(str::to_string))
        .collect()
}
