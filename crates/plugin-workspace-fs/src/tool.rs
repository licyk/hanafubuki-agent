use std::sync::Arc;

use hanafubuki_agent_approval::{
    ApprovalAction, ApprovalActionKind, AuthorizedAction, PermissionRequirement,
};
use hanafubuki_agent_contracts::{
    AgentActivityAction, AgentMemoryContextEffect, AgentToolDisplayMetadata, AgentToolError,
    AgentToolHandler, BlockingService, ToolAvailability, ToolDescriptor, ToolEffect, ToolFuture,
    ToolInvocation, ToolPlanContext, ToolResult,
};
use hanafubuki_agent_tool_contracts::{
    FreeformToolSpec, FunctionToolSpec, ToolContractError, ToolExecutionClass, ToolExposure,
    ToolName, ToolSpec,
};
use hanafubuki_agent_workspace_fs::{WorkspaceFsResult, WorkspaceFsService};

use crate::arguments::parse;
use crate::specs::{apply_patch_freeform, apply_patch_function, spec};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FsToolKind {
    ReadFile,
    ApplyPatch,
}

impl FsToolKind {
    pub(crate) const ALL: [Self; 2] = [Self::ReadFile, Self::ApplyPatch];

    fn name(self) -> &'static str {
        match self {
            Self::ReadFile => "read_file",
            Self::ApplyPatch => "apply_patch",
        }
    }

    fn effect(self) -> ToolEffect {
        match self {
            Self::ReadFile => ToolEffect::ReadOnly,
            Self::ApplyPatch => ToolEffect::Mutating,
        }
    }
}

/// One workspace filesystem tool. Every call prepares an immutable plan from
/// the workspace policy; reads need no approval, writes need approval of the
/// plan's exact action, and `WorkspaceFsService::execute` re-prepares and
/// re-checks that action before any I/O.
pub(crate) struct FsTool {
    kind: FsToolKind,
    files: WorkspaceFsService,
    blocking: Arc<BlockingService>,
    descriptor: ToolDescriptor,
    freeform: Option<FreeformToolSpec>,
}

struct FsInvocation {
    service: WorkspaceFsService,
    turn: hanafubuki_agent_contracts::TurnExtensions,
    directories: [Option<String>; 2],
}

impl FsInvocation {
    fn new(service: &WorkspaceFsService, invocation: &ToolInvocation) -> Self {
        Self {
            service: service.clone(),
            turn: invocation.turn.clone(),
            directories: ["workdir", "cd"].map(|name| {
                invocation
                    .arguments
                    .get(name)
                    .and_then(|v| v.as_str())
                    .map(str::to_owned)
            }),
        }
    }

    fn files(
        self,
        request: &hanafubuki_agent_workspace_fs::WorkspaceFsRequest,
    ) -> Result<WorkspaceFsService, hanafubuki_agent_workspace_fs::WorkspaceFsError> {
        let mut files = match self.turn.get::<hanafubuki_agent_contracts::TurnWorkspace>() {
            Some(workspace) => self.service.with_workspace_roots(workspace.roots.clone())?,
            None => self.service,
        };
        if let hanafubuki_agent_workspace_fs::WorkspaceFsRequest::ApplyPatch(patch) = request {
            files = files.select_patch_environment(&patch.patch)?;
            for dir in self.directories.into_iter().flatten() {
                files = files.with_patch_workdir(&dir)?;
            }
            if let Some(roots) = self
                .turn
                .get::<hanafubuki_agent_sandbox::SandboxSettings>()
                .and_then(|sandbox| {
                    sandbox
                        .policy(&files.workspace_roots())
                        .resolved_write_roots()
                })
            {
                let (writable, excluded): (Vec<_>, Vec<_>) =
                    roots.into_iter().map(|r| (r.root, r.read_only)).unzip();
                files = files
                    .with_patch_writable_roots(writable, excluded.into_iter().flatten().collect());
            }
        }
        Ok(files)
    }
}

impl FsTool {
    pub(crate) fn new(
        kind: FsToolKind,
        files: WorkspaceFsService,
        blocking: Arc<BlockingService>,
    ) -> Result<Self, ToolContractError> {
        let spec = spec(kind);
        let environments = files.patch_environment_hint();
        Ok(Self {
            kind,
            files,
            blocking,
            descriptor: ToolDescriptor {
                name: ToolName::parse(kind.name())?,
                description: spec.description.to_string(),
                input_schema: spec.input_schema,
                exposure: ToolExposure::Direct,
                // Filesystem reads are serialized with the session's writes.
                execution_class: ToolExecutionClass::Exclusive,
                effect: kind.effect(),
                action: AgentActivityAction::fixed(kind.name()),
                memory_effect: AgentMemoryContextEffect::None,
                timeout: None,
            },
            freeform: match kind {
                FsToolKind::ApplyPatch => Some(apply_patch_freeform(environments.as_deref())?),
                _ => None,
            },
        })
    }
}

impl AgentToolHandler for FsTool {
    fn descriptor(&self) -> &ToolDescriptor {
        &self.descriptor
    }

    fn availability(&self, plan: &ToolPlanContext) -> ToolAvailability {
        match &self.freeform {
            Some(freeform) if plan.freeform_tools => ToolAvailability::Freeform(freeform.clone()),
            _ => ToolAvailability::Function,
        }
    }

    fn function_spec(&self) -> Option<ToolSpec> {
        match self.kind {
            FsToolKind::ApplyPatch => {
                let spec = apply_patch_function();
                let mut description = spec.description.to_owned();
                if let Some(hint) = self.files.patch_environment_hint() {
                    description.push_str(&hint);
                }
                Some(ToolSpec::Function(FunctionToolSpec {
                    name: self.descriptor.name.clone(),
                    description,
                    input_schema: spec.input_schema,
                    strict: false,
                    deferred: false,
                }))
            }
            _ => None,
        }
    }

    fn permission<'a>(
        &'a self,
        invocation: &'a ToolInvocation,
    ) -> ToolFuture<'a, Result<PermissionRequirement<ApprovalAction>, AgentToolError>> {
        Box::pin(async move {
            let (request, _) = parse(self.kind, &invocation.arguments)?;
            let context = FsInvocation::new(&self.files, invocation);
            let prepared = self
                .blocking
                .run("agent workspace-fs prepare", move || {
                    context
                        .files(&request)?
                        .prepare(&request)
                        .map(|prepared| prepared.action().clone())
                })
                .await?;
            Ok(match prepared {
                Ok(action) if action.kind == ApprovalActionKind::FileRead => {
                    PermissionRequirement::NotRequired
                }
                Ok(action) => PermissionRequirement::ReviewRequired(action),
                Err(error) => PermissionRequirement::Forbidden {
                    reason: error.to_string(),
                },
            })
        })
    }

    fn invoke(
        &self,
        invocation: ToolInvocation,
        approval: Option<AuthorizedAction>,
    ) -> ToolFuture<'_, Result<ToolResult, AgentToolError>> {
        Box::pin(async move {
            let (request, notes) = parse(self.kind, &invocation.arguments)?;
            let context = FsInvocation::new(&self.files, &invocation);
            let cancellation = invocation.cancellation.clone();
            let result = self
                .blocking
                .run("agent workspace-fs execute", move || {
                    context
                        .files(&request)?
                        .execute(&request, approval.as_ref(), &cancellation)
                })
                .await?;
            let result = match result {
                Err(hanafubuki_agent_workspace_fs::WorkspaceFsError::PatchFailed {
                    reason,
                    applied,
                }) => {
                    let metadata = crate::receipts::patch_metadata(
                        &applied,
                        &invocation.arguments,
                        Some(&reason),
                    );
                    return Ok(ToolResult::model_visible_error(
                        serde_json::json!({"error":reason, "applied":applied}),
                    )
                    .with_display_metadata(metadata));
                }
                Err(_) if invocation.cancellation.is_cancelled() => {
                    return Err(AgentToolError::Cancelled)
                }
                Err(error) => return Err(AgentToolError::Failed(error.to_string())),
                Ok(result) => result,
            };
            if let WorkspaceFsResult::FileRead(read) = &result {
                let mut text = crate::read_view::render_model_text(read);
                if let Some(adjustments) = notes.render() {
                    if !text.is_empty() {
                        text.push_str("\n\n");
                    }
                    text.push_str(&adjustments);
                }
                let output = hanafubuki_agent_tool_contracts::ToolOutput {
                    content: vec![hanafubuki_agent_tool_contracts::ToolOutputContent::Text {
                        text,
                    }],
                    structured_content: None,
                    is_error: false,
                };
                return Ok(ToolResult::from(output));
            }
            let metadata = match &result {
                WorkspaceFsResult::PatchApplied(applied) => {
                    crate::receipts::patch_metadata(applied, &invocation.arguments, None)
                }
                _ => AgentToolDisplayMetadata::default(),
            };
            serde_json::to_value(result)
                .map(|value| {
                    ToolResult::success(value)
                        .with_argument_notes(&notes)
                        .with_display_metadata(metadata)
                })
                .map_err(|error| AgentToolError::Failed(error.to_string()))
        })
    }
}
