//! Dynamic tool source and HTTP tool handler for v2 extensions.
//!
//! Reads live `ContributionSnapshot::tools` on every sampling step so
//! extensions can add, update, or remove tools without restarting.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use hanafubuki_agent_approval::{
    ApprovalAction, ApprovalActionKind, ApprovalOrigin, ApprovalRiskClass, AuthorizedAction,
    PermissionRequirement,
};
use hanafubuki_agent_contracts::extensions::{
    DynamicToolEffect, DynamicToolExecution, DynamicToolRisk, DynamicToolSpec, ToolDisplayHint,
};
use hanafubuki_agent_contracts::{
    AgentActivityAction, AgentExecutionProgressStatus, AgentMemoryContextEffect,
    AgentToolDisplayMetadata, AgentToolError, AgentToolHandler, AgentToolProgressUpdate,
    AgentToolSource, SourcedTool, ToolContextFragment, ToolDescriptor, ToolEffect, ToolFuture,
    ToolInvocation, ToolResult, ToolSourceContribution, ToolSourceStep, ToolSourceTrust,
};
use hanafubuki_agent_packages::PluginId;
use hanafubuki_agent_tool_contracts::{
    canonical_base64, canonical_json, canonical_media_type, ToolExecutionClass, ToolExposure,
    ToolGeneration, ToolId, ToolName, ToolOutput, ToolOutputContent, ToolOutputImageDetail,
    ToolProviderId,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

use super::DynamicHub;
use crate::http_runtime::ExtensionClient;

const KERNEL_MARGIN: Duration = Duration::from_secs(2);
const MAX_TOOL_TIMEOUT_SECS: f64 = 3600.0;
static NEXT_PROGRESS_EXEC_ID: AtomicU64 = AtomicU64::new(1);

pub(super) struct DynamicToolSource {
    hub: Arc<DynamicHub>,
}

impl DynamicToolSource {
    pub(super) fn new(hub: Arc<DynamicHub>) -> Self {
        Self { hub }
    }

    fn planned_tools(&self) -> Vec<SourcedTool> {
        let mut out = Vec::new();
        for (owner, snapshot) in self.hub.active_snapshots() {
            let Ok(plugin_id) = PluginId::parse(&owner) else {
                continue;
            };
            let Some(client) = self.hub.client(&owner) else {
                continue;
            };
            let provider = format!(
                "plugin.{}.{}",
                plugin_id.plugin_name, plugin_id.marketplace_name
            );
            let Ok(provider_id) = ToolProviderId::parse(provider) else {
                continue;
            };
            let ns = sanitize_namespace(&plugin_id.plugin_name);
            for spec in &snapshot.tools {
                if let Some(tool) = build_sourced_tool(
                    &owner,
                    &ns,
                    &provider_id,
                    spec,
                    client.clone(),
                    self.hub.call_timeout(),
                ) {
                    out.push(tool);
                }
            }
        }
        out
    }
}

impl AgentToolSource for DynamicToolSource {
    fn id(&self) -> &str {
        "plugin-extensions-v2"
    }

    fn trust(&self) -> ToolSourceTrust {
        ToolSourceTrust::Optional
    }

    fn configuration_tool_names(&self) -> Vec<String> {
        self.planned_tools()
            .into_iter()
            .map(|tool| tool.handler.descriptor().name.flattened_alias())
            .collect()
    }

    fn contribute<'a>(
        &'a self,
        step: &'a ToolSourceStep,
    ) -> ToolFuture<'a, Result<ToolSourceContribution, AgentToolError>> {
        Box::pin(async move {
            if step.cancellation.is_cancelled() {
                return Err(AgentToolError::Cancelled);
            }
            Ok(ToolSourceContribution::from_tools(self.planned_tools()))
        })
    }
}

fn sanitize_namespace(plugin: &str) -> String {
    plugin
        .chars()
        .map(|ch| match ch {
            'A'..='Z' | 'a'..='z' | '0'..='9' | '_' | '-' => ch,
            _ => '_',
        })
        .collect()
}

fn build_sourced_tool(
    owner: &str,
    namespace: &str,
    provider_id: &ToolProviderId,
    spec: &DynamicToolSpec,
    client: ExtensionClient,
    default_timeout: Duration,
) -> Option<SourcedTool> {
    let name = ToolName::namespaced(vec![namespace.to_string()], spec.name.clone()).ok()?;
    let tool_id = ToolId::parse(spec.name.clone()).ok()?;
    let timeout = spec
        .timeout_seconds
        .filter(|secs| *secs > 0.0 && *secs <= MAX_TOOL_TIMEOUT_SECS)
        .map(Duration::from_secs_f64)
        .unwrap_or(default_timeout);
    let schema = Value::Object(spec.input_schema.clone());
    let effect = match spec.effect {
        DynamicToolEffect::ReadOnly => ToolEffect::ReadOnly,
        DynamicToolEffect::Mutating => ToolEffect::Mutating,
    };
    let execution_class = match spec.execution_class {
        DynamicToolExecution::ConcurrentRead => ToolExecutionClass::ConcurrentRead,
        DynamicToolExecution::Exclusive => ToolExecutionClass::Exclusive,
    };
    let risk_class = match spec.risk_class {
        DynamicToolRisk::Low => ApprovalRiskClass::Low,
        DynamicToolRisk::Medium => ApprovalRiskClass::Medium,
        DynamicToolRisk::High => ApprovalRiskClass::High,
    };
    let identity = serde_json::to_vec(&json!([
        owner,
        spec.name,
        spec.description,
        canonical_json(&schema),
        timeout.as_millis().to_string(),
        spec.effect,
        spec.execution_class,
        spec.risk_class,
    ]))
    .ok()?;
    let generation = ToolGeneration(Sha256::digest(&identity).into());
    let descriptor = ToolDescriptor {
        name,
        description: spec.description.clone(),
        input_schema: schema,
        exposure: ToolExposure::Direct,
        execution_class,
        effect,
        action: AgentActivityAction::USE_TOOL,
        memory_effect: AgentMemoryContextEffect::PollutesContribution,
        timeout: Some(timeout.saturating_add(KERNEL_MARGIN)),
    };
    let handler = DynamicHttpTool {
        owner: owner.to_string(),
        descriptor,
        provider_id: provider_id.clone(),
        local_name: spec.name.clone(),
        generation,
        risk_class,
        timeout,
        client,
    };
    Some(SourcedTool {
        provider_id: provider_id.clone(),
        tool_id,
        generation,
        namespace_description: Some(format!("Tools of the extension {owner}.")),
        subject: Some(format!("extension {owner}")),
        trust: ToolSourceTrust::Optional,
        handler: Arc::new(handler),
    })
}

struct DynamicHttpTool {
    owner: String,
    descriptor: ToolDescriptor,
    provider_id: ToolProviderId,
    local_name: String,
    generation: ToolGeneration,
    risk_class: ApprovalRiskClass,
    timeout: Duration,
    client: ExtensionClient,
}

impl DynamicHttpTool {
    fn is_auto_allowed(&self) -> bool {
        self.descriptor.effect == ToolEffect::ReadOnly && self.risk_class == ApprovalRiskClass::Low
    }

    fn action(&self, arguments: &Value) -> Result<ApprovalAction, AgentToolError> {
        let canonical = serde_json::to_vec(&json!([
            self.provider_id.as_str(),
            self.local_name,
            hex::encode(self.generation.0),
            canonical_json(arguments),
        ]))
        .map_err(|error| AgentToolError::Failed(error.to_string()))?;
        ApprovalAction::from_canonical_bytes(
            ApprovalActionKind::PluginToolCall,
            self.risk_class,
            ApprovalOrigin::Model,
            format!(
                "Call the tool {} of the extension {}",
                self.local_name, self.owner
            ),
            &canonical,
        )
        .map_err(|error| AgentToolError::Failed(error.to_string()))
    }
}

impl AgentToolHandler for DynamicHttpTool {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    fn permission<'a>(
        &'a self,
        invocation: &'a ToolInvocation,
    ) -> ToolFuture<'a, Result<PermissionRequirement<ApprovalAction>, AgentToolError>> {
        Box::pin(async move {
            if invocation.cancellation.is_cancelled() {
                return Err(AgentToolError::Cancelled);
            }
            if self.is_auto_allowed() {
                return Ok(PermissionRequirement::NotRequired);
            }
            Ok(PermissionRequirement::ReviewRequired(
                self.action(&invocation.arguments)?,
            ))
        })
    }

    fn invoke(
        &self,
        invocation: ToolInvocation,
        approval: Option<AuthorizedAction>,
    ) -> ToolFuture<'_, Result<ToolResult, AgentToolError>> {
        Box::pin(async move {
            if !self.is_auto_allowed() {
                let expected = self.action(&invocation.arguments)?;
                if approval.as_ref().map(AuthorizedAction::action) != Some(&expected) {
                    return Err(AgentToolError::Failed(
                        "the extension tool's approval does not match this call".to_string(),
                    ));
                }
            }
            let ctx = &invocation.context;
            let body = json!({
                "name": self.local_name,
                "arguments": invocation.arguments,
                "call": {
                    "sessionId": ctx.session_id.value(),
                    "turnId": ctx.turn_id.value(),
                    "callId": ctx.call_id,
                },
            });
            let exec_id = NEXT_PROGRESS_EXEC_ID.fetch_add(1, Ordering::Relaxed);
            let mut started_progress = false;
            let mut next_offset: u64 = 0;
            let progress_sink = invocation.progress.clone();
            let cancel = invocation.cancellation.clone();

            let call = self
                .client
                .invoke_tool_stream(&body, self.timeout, |event| {
                    let text = event
                        .get("text")
                        .or_else(|| event.get("message"))
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    if text.is_empty() {
                        return;
                    }
                    if !started_progress {
                        started_progress = true;
                        progress_sink.report(AgentToolProgressUpdate::ExecutionStarted {
                            execution_id: exec_id,
                            generation: 1,
                            action: AgentActivityAction::USE_TOOL,
                            status: AgentExecutionProgressStatus::Running,
                        });
                    }
                    next_offset = next_offset.saturating_add(text.len() as u64);
                    progress_sink.report(AgentToolProgressUpdate::ExecutionOutput {
                        execution_id: exec_id,
                        generation: 1,
                        text: text.to_string(),
                        next_offset,
                        truncated: false,
                    });
                });

            let answer = tokio::select! {
                res = call => res,
                () = super::wait_cancelled(&cancel) => {
                    return Err(AgentToolError::Cancelled);
                }
            };

            if started_progress {
                progress_sink.report(AgentToolProgressUpdate::ExecutionStatus {
                    execution_id: exec_id,
                    generation: 1,
                    status: if answer.is_ok() {
                        AgentExecutionProgressStatus::Exited
                    } else {
                        AgentExecutionProgressStatus::Failed
                    },
                    exit_code: Some(if answer.is_ok() { 0 } else { 1 }),
                    cleanup_required: false,
                });
            }

            match answer {
                Ok(value) => Ok(decode_tool_result(value)),
                Err(error) => Err(AgentToolError::Failed(format!(
                    "the extension {} failed: {error}",
                    self.owner
                ))),
            }
        })
    }
}

fn decode_tool_result(value: Value) -> ToolResult {
    let Some(obj) = value.as_object() else {
        return match value {
            Value::String(text) => ToolOutput {
                content: vec![ToolOutputContent::Text { text }],
                structured_content: None,
                is_error: false,
            }
            .into(),
            other => ToolResult::success(other),
        };
    };

    let has_v2_envelope = obj.contains_key("text")
        || obj.contains_key("content")
        || obj.contains_key("structured")
        || obj.contains_key("structuredContent")
        || obj.contains_key("display")
        || obj.contains_key("context")
        || obj.contains_key("isError");
    if !has_v2_envelope {
        return ToolResult::success(value);
    }

    let is_error = obj.get("isError").and_then(Value::as_bool).unwrap_or(false);
    let structured_content = obj
        .get("structured")
        .or_else(|| obj.get("structuredContent"))
        .cloned();
    let mut content = Vec::new();
    if let Some(text) = obj.get("text").and_then(Value::as_str) {
        content.push(ToolOutputContent::Text {
            text: text.to_string(),
        });
    }
    if let Some(items) = obj.get("content").and_then(Value::as_array) {
        for item in items {
            if let Some(parsed) = parse_content_item(item) {
                content.push(parsed);
            }
        }
    }
    if content.is_empty() {
        if let Some(ref structured) = structured_content {
            content.push(ToolOutputContent::Structured {
                value: canonical_json(structured),
            });
        }
    }

    let mut result = ToolResult::from(ToolOutput {
        content,
        structured_content,
        is_error,
    });
    if let Some(display_val) = obj.get("display") {
        if let Ok(hint) = serde_json::from_value::<ToolDisplayHint>(display_val.clone()) {
            result = result.with_display_metadata(AgentToolDisplayMetadata {
                extension_display: Some(hint),
                ..Default::default()
            });
        }
    }
    if let Some(ctx_obj) = obj.get("context").and_then(Value::as_object) {
        if let (Some(source), Some(name), Some(text)) = (
            ctx_obj.get("source").and_then(Value::as_str),
            ctx_obj.get("name").and_then(Value::as_str),
            ctx_obj.get("content").and_then(Value::as_str),
        ) {
            result = result.with_context(ToolContextFragment {
                source: source.to_string(),
                name: name.to_string(),
                content: text.to_string(),
            });
        }
    }
    result
}

fn parse_content_item(item: &Value) -> Option<ToolOutputContent> {
    let obj = item.as_object()?;
    match obj.get("type").and_then(Value::as_str)? {
        "text" => Some(ToolOutputContent::Text {
            text: obj.get("text")?.as_str()?.to_string(),
        }),
        "image" => {
            let mime = canonical_media_type(obj.get("mimeType")?.as_str()?);
            let data = canonical_base64(obj.get("data")?.as_str()?.to_string());
            let detail = obj
                .get("detail")
                .and_then(|v| serde_json::from_value::<ToolOutputImageDetail>(v.clone()).ok());
            Some(ToolOutputContent::Image {
                mime_type: mime,
                data,
                detail,
            })
        }
        "structured" => Some(ToolOutputContent::Structured {
            value: obj.get("value")?.clone(),
        }),
        _ => None,
    }
}
