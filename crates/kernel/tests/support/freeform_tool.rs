//! A registered freeform tool, as `apply_patch` is: a `custom` tool where
//! the provider reads freeform tools, else the JSON function its handler
//! declares.

use hanafubuki_agent_approval::{ApprovalAction, AuthorizedAction, PermissionRequirement};
use hanafubuki_agent_contracts::{
    AgentActivityAction, AgentMemoryContextEffect, AgentToolError, AgentToolHandler, Register,
    ToolAvailability, ToolDescriptor, ToolEffect, ToolFuture, ToolInvocation, ToolPlanContext,
    ToolRegistry, ToolResult,
};
use hanafubuki_agent_tool_contracts::{
    FreeformToolFormat, FreeformToolSpec, FunctionToolSpec, ToolExecutionClass, ToolExposure,
    ToolName, ToolSpec,
};
use kardia_core::{Context, Inject, PluginDef, Service};

use hanafubuki_agent_kernel::test_support::FakeTools;

/// The freeform fixture's name.
pub const FREEFORM_TOOL: &str = "patch_like";

struct FreeformFixture {
    descriptor: ToolDescriptor,
}

impl AgentToolHandler for FreeformFixture {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    /// The function the tool is offered as where no freeform tool is sent:
    /// the raw text as its one argument.
    fn function_spec(&self) -> Option<ToolSpec> {
        Some(ToolSpec::Function(FunctionToolSpec {
            name: self.descriptor.name.clone(),
            description: "the patch as a string".to_string(),
            input_schema: serde_json::json!({
                "type": "object",
                "properties": { "patch": { "type": "string" } },
                "required": ["patch"]
            }),
            strict: false,
            deferred: false,
        }))
    }

    fn availability(&self, plan: &ToolPlanContext) -> ToolAvailability {
        if plan.freeform_tools {
            return ToolAvailability::Freeform(FreeformToolSpec {
                name: self.descriptor.name.clone(),
                description: "the patch as freeform text".to_string(),
                format: FreeformToolFormat {
                    format_type: "grammar".to_string(),
                    syntax: "lark".to_string(),
                    definition: "start: /(.|\\n)+/".to_string(),
                },
            });
        }
        ToolAvailability::Function
    }

    fn permission<'a>(
        &'a self,
        _invocation: &'a ToolInvocation,
    ) -> ToolFuture<'a, Result<PermissionRequirement<ApprovalAction>, AgentToolError>> {
        Box::pin(async { Ok(PermissionRequirement::NotRequired) })
    }

    fn invoke(
        &self,
        _invocation: ToolInvocation,
        _approval: Option<AuthorizedAction>,
    ) -> ToolFuture<'_, Result<ToolResult, AgentToolError>> {
        Box::pin(async { Ok(ToolResult::success(serde_json::json!({}))) })
    }
}

/// Mounts the freeform fixture on a `FakeTools` of the caller's suite.
pub async fn mount_freeform_tool(tools: &FakeTools) -> kardia_core::Fiber {
    let plugin = PluginDef::new(|ctx: Context, _| async move {
        let tools = ctx.get::<ToolRegistry>()?;
        tools.register(std::sync::Arc::new(FreeformFixture {
            descriptor: ToolDescriptor {
                name: ToolName::parse(FREEFORM_TOOL).unwrap(),
                description: "the patch as freeform text".to_string(),
                input_schema: serde_json::json!({
                    "type": "object",
                    "properties": { "patch": { "type": "string" } },
                    "required": ["patch"]
                }),
                exposure: ToolExposure::Direct,
                execution_class: ToolExecutionClass::Exclusive,
                effect: ToolEffect::Mutating,
                action: AgentActivityAction::USE_TOOL,
                memory_effect: AgentMemoryContextEffect::None,
                timeout: None,
            },
        }))?;
        Ok(())
    })
    .inject(Inject::new().with(<ToolRegistry as Service>::NAME));
    tools.mount(&plugin).await
}
