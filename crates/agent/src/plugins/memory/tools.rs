use crate::AgentMemoryApplication;
use hanafubuki_agent_approval::{ApprovalAction, AuthorizedAction, PermissionRequirement};
use hanafubuki_agent_contracts::{
    AgentActivityAction, AgentGeneration, AgentMemoryContextEffect, AgentRevision, AgentSessionId,
    AgentToolError, AgentToolHandler, AgentTurnId, SourcedTool, ToolCallContext, ToolDescriptor,
    ToolEffect, ToolFuture, ToolInvocation, ToolResult, ToolSourceStep, ToolSourceTrust,
};
use hanafubuki_agent_kernel::ModelToolSpec;
use hanafubuki_agent_tool_contracts::{
    ToolExecutionClass, ToolExposure, ToolGeneration, ToolId, ToolName, ToolProviderId,
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::sync::Arc;

use hanafubuki_agent_foundation::memory_version::MemoryVersion;

const LIST_AGENT_MEMORIES: &str = "list";
const SEARCH_AGENT_MEMORIES: &str = "search";
const READ_AGENT_MEMORY: &str = "read";
pub(super) const MEMORY_TOOL_NAMES: [&str; 4] = [
    LIST_AGENT_MEMORIES,
    SEARCH_AGENT_MEMORIES,
    READ_AGENT_MEMORY,
    APPEND_MEMORY_NOTE_TOOL,
];
const APPEND_MEMORY_NOTE_TOOL: &str = "add_ad_hoc_note";

/// The tools for the session's memory version, including before its first publication.
pub(crate) fn memory_tools(
    memory: AgentMemoryApplication,
    version: Option<MemoryVersion>,
    step: &ToolSourceStep,
) -> Result<Vec<SourcedTool>, AgentToolError> {
    use serde_json::json;
    let Some(version) = version else {
        return Ok(Vec::new());
    };
    let string = json!({"type":"string"});
    let number = json!({"type":"integer","minimum":1});
    let boolean = json!({"type":"boolean"});
    let specs = [
        (
            LIST_AGENT_MEMORIES,
            "List files and directories in memory.",
            json!({"path":string, "cursor":string, "max_results":number}),
            vec![],
        ),
        (
            SEARCH_AGENT_MEMORIES,
            "Search memory files for substrings on a line or within a line window.",
            json!({
                "queries": {"type":"array","items":string},
                "path":string, "cursor":string, "max_results":number,
                "case_sensitive":boolean, "normalized":boolean,
                "context_lines":{"type":"integer","minimum":0},
                "match_mode": {
                    "type":"object",
                    "properties":{
                        "type":{"type":"string","enum":["any","all_on_same_line","all_within_lines"]},
                        "line_count":number
                    },
                    "required":["type"]
                }
            }),
            vec!["queries"],
        ),
        (
            READ_AGENT_MEMORY,
            "Read a memory file by relative path, optionally selecting a range of lines.",
            json!({"path":string, "line_offset":number, "max_lines":number}),
            vec!["path"],
        ),
        (
            APPEND_MEMORY_NOTE_TOOL,
            "Only when the user explicitly requests a memory update, create one Markdown note named YYYY-MM-DDTHH-MM-SS-<slug>.md for the next consolidation.",
            json!({"filename":string, "note":string}),
            vec!["filename","note"],
        ),
    ];
    specs.into_iter().map(|(name,description,properties,required)| {
        let admission = (name == APPEND_MEMORY_NOTE_TOOL).then_some(FrozenMemoryNoteAdmission {
            session_id:step.session_id,
            turn_id:step.turn_id,
            generation:step.generation,
            request_revision:step.session_revision
        });
        let schema = json!({
            "type":"object", "properties":properties, "required":required, "additionalProperties":false
        });
        memory_tool(memory.clone(), version, name, description, schema, admission)
    }).collect()
}

/// One memory tool. The read tools are concurrent reads; the note tool, which
/// exists only with a note admission, writes and runs exclusively.
fn memory_tool(
    memory: AgentMemoryApplication,
    version: MemoryVersion,
    name: &str,
    description: &str,
    input_schema: Value,
    note_admission: Option<FrozenMemoryNoteAdmission>,
) -> Result<SourcedTool, AgentToolError> {
    let invalid = |_| AgentToolError::Failed(format!("memory tool {name} is invalid"));
    // The generation digests the spec as it was first published (strict) and
    // the admission, so a persisted selection keeps naming the same tool.
    let model_spec = ModelToolSpec {
        name: name.to_string(),
        description: description.to_string(),
        input_schema,
        strict: true,
    };
    let admission_fingerprint = note_admission.as_ref().map(|admission| {
        (
            admission.session_id.value(),
            admission.turn_id.value(),
            admission.generation.value(),
            admission.request_revision.value(),
        )
    });
    let canonical = serde_json::to_vec(&(&model_spec, version, admission_fingerprint))
        .map_err(|error| AgentToolError::Failed(error.to_string()))?;
    let writes = note_admission.is_some();
    let descriptor = ToolDescriptor {
        name: ToolName::namespaced(vec!["memories".into()], name).map_err(invalid)?,
        description: model_spec.description,
        input_schema: model_spec.input_schema,
        exposure: ToolExposure::Direct,
        execution_class: if writes {
            ToolExecutionClass::Exclusive
        } else {
            ToolExecutionClass::ConcurrentRead
        },
        effect: if writes {
            ToolEffect::Mutating
        } else {
            ToolEffect::ReadOnly
        },
        action: AgentActivityAction::USE_TOOL,
        memory_effect: AgentMemoryContextEffect::None,
        timeout: None,
    };
    Ok(SourcedTool {
        handler: Arc::new(MemoryTool {
            memory,
            descriptor,
            version,
            note_admission,
        }),
        provider_id: ToolProviderId::parse("memory").map_err(invalid)?,
        tool_id: ToolId::parse(name).map_err(invalid)?,
        generation: ToolGeneration(Sha256::digest(canonical).into()),
        namespace_description: Some("Cross-session memories".into()),
        subject: Some("Agent memory".to_string()),
        trust: ToolSourceTrust::Required,
    })
}

/// The turn a note tool was planned for. The tool may only write on behalf of
/// that exact turn, so a registration cannot outlive its context.
#[derive(Clone)]
struct FrozenMemoryNoteAdmission {
    session_id: AgentSessionId,
    turn_id: AgentTurnId,
    generation: AgentGeneration,
    request_revision: AgentRevision,
}

struct MemoryTool {
    version: MemoryVersion,
    memory: AgentMemoryApplication,
    descriptor: ToolDescriptor,
    note_admission: Option<FrozenMemoryNoteAdmission>,
}

impl AgentToolHandler for MemoryTool {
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
            if self.descriptor.name.local_name() == APPEND_MEMORY_NOTE_TOOL {
                validate_frozen_note_context(self.note_admission.as_ref(), &invocation.context)?;
            }
            Ok(PermissionRequirement::NotRequired)
        })
    }

    fn invoke(
        &self,
        invocation: ToolInvocation,
        _approval: Option<AuthorizedAction>,
    ) -> ToolFuture<'_, Result<ToolResult, AgentToolError>> {
        Box::pin(async move {
            if invocation.cancellation.is_cancelled() {
                return Err(AgentToolError::Cancelled);
            }
            if let Some(admission) = &self.note_admission {
                validate_frozen_note_context(Some(admission), &invocation.context)?;
            }
            let repo = self
                .memory
                .repository_for(self.version)
                .map_err(AgentToolError::Failed)?;
            let backend = hanafubuki_agent_memory::retrieval::LocalMemoriesBackend::published(
                repo.paths().artifacts.clone(),
                repo.user_note_workspace().map_err(failed)?,
            );
            let args = invocation.arguments;
            let output = match self.descriptor.name.local_name() {
                LIST_AGENT_MEMORIES => {
                    serde_json::to_value(backend.list(decode(args)?).map_err(failed)?)
                }
                SEARCH_AGENT_MEMORIES => {
                    serde_json::to_value(backend.search(decode(args)?).map_err(failed)?)
                }
                READ_AGENT_MEMORY => {
                    serde_json::to_value(backend.read(decode(args)?).map_err(failed)?)
                }
                APPEND_MEMORY_NOTE_TOOL => {
                    repo.add_user_note(decode(args)?).map_err(failed)?;
                    self.memory.signal_scan(None);
                    Ok(serde_json::json!({}))
                }
                _ => return Err(AgentToolError::Failed("unknown memory tool".into())),
            };
            output.map(ToolResult::success).map_err(failed)
        })
    }
}

fn validate_frozen_note_context(
    admission: Option<&FrozenMemoryNoteAdmission>,
    context: &ToolCallContext,
) -> Result<(), AgentToolError> {
    let admission = admission.ok_or_else(|| {
        AgentToolError::Failed(
            "the current user turn did not explicitly admit a memory note".into(),
        )
    })?;
    if admission.session_id != context.session_id
        || admission.turn_id != context.turn_id
        || admission.generation != context.generation
    {
        return Err(AgentToolError::Failed(
            "memory note admission does not match the current turn".into(),
        ));
    }
    Ok(())
}

fn decode<T: serde::de::DeserializeOwned>(value: Value) -> Result<T, AgentToolError> {
    serde_json::from_value(value).map_err(failed)
}
fn failed(error: impl std::fmt::Display) -> AgentToolError {
    AgentToolError::Failed(error.to_string())
}
