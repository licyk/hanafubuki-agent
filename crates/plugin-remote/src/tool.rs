//! `remote_agent`: driving the peer as a tool the model may call.
//!
//! Off unless `[pluginOptions.remote] exposeAsTool` is set. When on, the
//! tool answers with a turn's **summary and final answer**, not its event
//! stream: a few hundred events in the model's context buy nothing, and the
//! full stream is still visible to the host ([`crate::RemoteEvent`]).
//!
//! It drives the endpoint **this row is configured for** and nothing else.
//! A tool that took a URL would let the model reach any host, which is a
//! different thing from "the other Agent this machine already talks to".

use std::sync::Arc;

use hanafubuki_agent_approval::{ApprovalAction, AuthorizedAction, PermissionRequirement};
use hanafubuki_agent_contracts::{
    AgentActivityAction, AgentMemoryContextEffect, AgentToolError, AgentToolHandler,
    ToolDescriptor, ToolEffect, ToolFuture, ToolInvocation, ToolResult,
};
use hanafubuki_agent_tool_contracts::{
    ToolContractError, ToolExecutionClass, ToolExposure, ToolName,
};
use serde_json::{json, Value};

use crate::event::RemoteEvent;
use crate::service::RemoteAgentService;

/// The tool's name.
pub(crate) const REMOTE_AGENT_TOOL: &str = "remote_agent";

pub(crate) struct RemoteAgentTool {
    service: Arc<RemoteAgentService>,
    descriptor: ToolDescriptor,
}

impl RemoteAgentTool {
    pub(crate) fn new(service: Arc<RemoteAgentService>) -> Result<Self, ToolContractError> {
        Ok(Self {
            service,
            descriptor: ToolDescriptor {
                name: ToolName::parse(REMOTE_AGENT_TOOL)?,
                description: "Send one prompt to the Agent this machine is configured to reach \
                              and answer with the turn's final message. Use it when the work \
                              belongs on that Agent rather than here. It reports what the turn \
                              concluded, not every step it took."
                    .to_string(),
                input_schema: json!({
                    "type": "object",
                    "properties": {
                        "prompt": {
                            "type": "string",
                            "minLength": 1,
                            "description": "What to ask the peer's Agent"
                        },
                        "sessionId": {
                            "type": "integer",
                            "minimum": 1,
                            "description": "A peer session to continue; a new one is made when this is absent"
                        }
                    },
                    "required": ["prompt"],
                    "additionalProperties": false
                }),
                exposure: ToolExposure::Direct,
                // One prompt at a time: a second call while a turn runs is a contract
                // this tool does not offer.
                execution_class: ToolExecutionClass::Exclusive,
                effect: ToolEffect::ReadOnly,
                action: AgentActivityAction::USE_TOOL,
                memory_effect: AgentMemoryContextEffect::None,
                timeout: None,
            },
        })
    }
}

impl AgentToolHandler for RemoteAgentTool {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    /// A peer call needs no local permission of its own: what the peer does
    /// with the prompt is decided by the peer's own approval policy, which is
    /// where the work actually happens.
    fn permission<'a>(
        &'a self,
        _invocation: &'a ToolInvocation,
    ) -> ToolFuture<'a, Result<PermissionRequirement<ApprovalAction>, AgentToolError>> {
        Box::pin(async move { Ok(PermissionRequirement::NotRequired) })
    }

    fn invoke<'a>(
        &'a self,
        invocation: ToolInvocation,
        _approved: Option<AuthorizedAction>,
    ) -> ToolFuture<'a, Result<ToolResult, AgentToolError>> {
        Box::pin(async move {
            let arguments = invocation.arguments;
            let prompt = arguments
                .get("prompt")
                .and_then(Value::as_str)
                .filter(|prompt| !prompt.trim().is_empty())
                .ok_or_else(|| AgentToolError::Failed("`prompt` is required".to_string()))?;
            let session_id = match arguments.get("sessionId").and_then(Value::as_u64) {
                Some(session_id) => {
                    // Taking a session over is what makes it this client's, so
                    // the events below are the ones this call started.
                    self.service
                        .resume(session_id)
                        .await
                        .map_err(AgentToolError::Failed)?;
                    session_id
                }
                None => self
                    .service
                    .create_session(None, None)
                    .await
                    .map_err(AgentToolError::Failed)?,
            };
            let mut events = self
                .service
                .subscribe()
                .map_err(AgentToolError::Failed)?;
            let receipt = self
                .service
                .prompt(session_id, prompt)
                .await
                .map_err(AgentToolError::Failed)?;
            let answer = self
                .await_turn(&mut events, session_id, &receipt.turn_id)
                .await?;
            Ok(ToolResult::success(serde_json::json!(answer)))
        })
    }
}

impl RemoteAgentTool {
    /// Waits for the turn `turn_id` to end and returns what it said.
    ///
    /// A turn already running is refused rather than queued behind: the model
    /// asked for an answer, and "waiting behind someone else's work" is not
    /// one.
    async fn await_turn(
        &self,
        events: &mut tokio::sync::broadcast::Receiver<RemoteEvent>,
        session_id: u64,
        turn_id: &str,
    ) -> Result<String, AgentToolError> {
        let wanted = session_id.to_string();
        let mut answer = String::new();
        loop {
            let event = match events.recv().await {
                Ok(event) => event,
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                Err(tokio::sync::broadcast::error::RecvError::Closed) => {
                    return Err(AgentToolError::Failed(
                        "the peer's events stopped before the turn ended".to_string(),
                    ));
                }
            };
            let RemoteEvent::SessionEvent {
                session_id: from,
                event,
            } = event
            else {
                continue;
            };
            if from != wanted {
                continue;
            }
            if event.get("turnId").and_then(Value::as_str) != Some(turn_id) {
                continue;
            }
            let kind = event.get("kind").cloned().unwrap_or(Value::Null);
            match kind.get("type").and_then(Value::as_str).unwrap_or_default() {
                "assistant_text_delta" => {
                    if let Some(delta) = kind.get("delta").and_then(Value::as_str) {
                        answer.push_str(delta);
                    }
                }
                "turn_completed" => return Ok(summary(&answer, "the turn completed")),
                "turn_cancelled" => return Ok(summary(&answer, "the turn was cancelled")),
                "turn_failed" => {
                    let why = kind
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("the turn failed");
                    return Ok(summary(&answer, why));
                }
                _ => {}
            }
        }
    }
}

/// What the model is told: the answer, and how the turn ended when it did not
/// end well.
fn summary(answer: &str, ending: &str) -> String {
    let answer = answer.trim();
    if answer.is_empty() {
        return ending.to_string();
    }
    format!("{answer}\n\n({ending})")
}
