//! Model-visible descriptions and schemas. Moving a tool between crates must
//! not change these; the Agent's model-request goldens pin them.

use hanafubuki_agent_tool_contracts::{
    FreeformToolFormat, FreeformToolSpec, ToolContractError, ToolName,
};
use serde_json::{json, Value};

use crate::tool::FsToolKind;

pub(crate) struct FsToolSpec {
    pub description: &'static str,
    pub input_schema: Value,
}

pub(crate) fn spec(kind: FsToolKind) -> FsToolSpec {
    match kind {
        FsToolKind::ReadFile => object(
            "Read a UTF-8 text file (up to 128 MiB) as numbered lines. offset is the 1-based first line to read (default 1); limit is how many lines to read (default 2000). Each page respects an internal byte budget and cuts very long lines. When the page does not reach the end of the file, the trailing note gives the offset to pass next.",
            json!({
                "path": bounded_string(4096),
                "offset": { "type": "integer", "minimum": 1 },
                "limit": { "type": "integer", "minimum": 1 }
            }),
            &["path"],
        ),
        FsToolKind::ApplyPatch => object(
            "Create, rewrite, rename, and delete files. Prefer this structured patch over shell commands that would write; shell commands can also write, with approval and inside the sandbox. The patch must use the *** Begin Patch / *** End Patch envelope and Add File, Delete File, or Update File sections. Add File with no '+' lines creates an empty file. Add File and Move to automatically create missing parent directories. Paths may be relative to the workspace or absolute; a path outside the workspace is written through the same approval flow as every other mutation.",
            json!({
                "patch": { "type": "string", "minLength": 1 }
            }),
            &["patch"],
        ),
    }
}

/// The Lark grammar of `apply_patch` for providers with freeform tools.
pub(crate) fn apply_patch_freeform(
    environments: Option<&str>,
) -> Result<FreeformToolSpec, ToolContractError> {
    let grammar = include_str!("apply_patch.lark");
    let definition = if environments.is_some() {
        grammar.replacen("start: begin_patch hunk+ end_patch","start: begin_patch environment_id? hunk+ end_patch\nenvironment_id: \"*** Environment ID: \" filename LF",1)
    } else {
        grammar.to_owned()
    };
    Ok(FreeformToolSpec {
        name: ToolName::parse("apply_patch")?,
        description: "Use this tool to edit files with a Codex patch. Add File and Move to automatically create missing parent directories. This is a FREEFORM tool, so provide the patch directly without JSON.".to_string() + environments.unwrap_or(""),
        format: FreeformToolFormat {
            format_type: "grammar".to_string(),
            syntax: "lark".to_string(),
            definition,
        },
    })
}

fn object(description: &'static str, properties: Value, required: &[&str]) -> FsToolSpec {
    FsToolSpec {
        description,
        input_schema: json!({
            "type": "object",
            "properties": properties,
            "required": required,
            "additionalProperties": false
        }),
    }
}

/// `apply_patch` where the Provider takes no freeform tool: the patch is the
/// single string argument, whatever format it is written in (the two are
/// parsed alike, see `arguments::apply_patch`).
pub(crate) fn apply_patch_function() -> FsToolSpec {
    object(
        "Use this tool to edit files with a Codex patch. Add File and Move to \
         automatically create missing parent directories. Provide the patch, \
         which begins with `*** Begin Patch` and ends with `*** End Patch`, as \
         the `patch` string.",
        json!({ "patch": { "type": "string" } }),
        &["patch"],
    )
}

fn bounded_string(maximum: usize) -> Value {
    json!({ "type": "string", "minLength": 1, "maxLength": maximum })
}
