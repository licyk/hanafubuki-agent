//! The model receives a boolean. The transcript uses the same committed
//! output and the original arguments to describe the editor capability.
use hanafubuki_agent_approval::{ApprovalAction, AuthorizedAction, PermissionRequirement};
use hanafubuki_agent_contracts::{
    structured_output, verify_tool_approval, AgentActivityAction, AgentMemoryContextEffect,
    AgentToolDisplay, AgentToolError, AgentToolHandler, AgentToolPresenter, ToolDescriptor,
    ToolEffect, ToolFuture, ToolInvocation, ToolResult,
};
use hanafubuki_agent_tool_contracts::{ToolExecutionClass, ToolExposure, ToolName, ToolOutput};
use serde_json::{json, Value};

use super::Languages;

const NAME: &str = "editor_supports";

pub(super) struct SupportsLanguage(ToolDescriptor);

impl SupportsLanguage {
    pub(super) fn new() -> Result<Self, kardia_core::Error> {
        Ok(Self(ToolDescriptor {
            name: ToolName::parse(NAME).map_err(kardia_core::Error::new)?,
            description: "Checks whether the editor supports a language.".into(),
            input_schema: json!({
                "type": "object", "properties": {"language": {"type":"string"}},
                "required": ["language"], "additionalProperties": false
            }),
            exposure: ToolExposure::Direct,
            execution_class: ToolExecutionClass::ConcurrentRead,
            effect: ToolEffect::ReadOnly,
            action: AgentActivityAction::USE_TOOL,
            memory_effect: AgentMemoryContextEffect::None,
            timeout: None,
        }))
    }
}

impl AgentToolHandler for SupportsLanguage {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.0
    }

    fn permission<'a>(
        &'a self,
        _: &'a ToolInvocation,
    ) -> ToolFuture<'a, Result<PermissionRequirement<ApprovalAction>, AgentToolError>> {
        Box::pin(async { Ok(PermissionRequirement::NotRequired) })
    }

    fn invoke(
        &self,
        invocation: ToolInvocation,
        approval: Option<AuthorizedAction>,
    ) -> ToolFuture<'_, Result<ToolResult, AgentToolError>> {
        Box::pin(async move {
            verify_tool_approval(None, approval.as_ref()).map_err(AgentToolError::Failed)?;
            let language = invocation.arguments["language"]
                .as_str()
                .ok_or_else(|| AgentToolError::Failed("language must be a string".into()))?;
            let catalog = invocation.turn.get::<Languages>().ok_or_else(|| {
                AgentToolError::Failed("The editor catalog is unavailable.".into())
            })?;
            let supported = catalog
                .0
                .iter()
                .any(|name| name.eq_ignore_ascii_case(language));
            Ok(ToolResult::success(json!({ "supported": supported })))
        })
    }
}

pub(super) struct LanguagePresenter;

impl AgentToolPresenter for LanguagePresenter {
    fn tools(&self) -> &[&'static str] {
        &[NAME]
    }

    fn subject(&self, _: &str, args: &Value) -> Option<String> {
        args["language"].as_str().map(str::to_owned)
    }

    fn display(&self, _: &str, args: &Value, output: &ToolOutput) -> Option<AgentToolDisplay> {
        let language = args["language"].as_str()?;
        let supported = structured_output(output)?["supported"].as_bool()?;
        let status = if supported {
            "available"
        } else {
            "unavailable"
        };
        Some(AgentToolDisplay::Text {
            text: format!("{language} syntax highlighting is {status}."),
        })
    }
}
