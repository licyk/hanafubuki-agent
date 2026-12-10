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
        FsToolKind::ListDirectory => object(
            "List a bounded directory tree after exact approval of its resolved root.",
            json!({
                "path": bounded_string(4096),
                "maxDepth": { "type": "integer", "minimum": 1, "maximum": 8 },
                "maxEntries": { "type": "integer", "minimum": 1, "maximum": 500 }
            }),
            &["path", "maxDepth", "maxEntries"],
        ),
        FsToolKind::SearchText => object(
            "Search with ripgrep regular expressions. Paths default to the working directory. Return one result per match with a 1-based byte column. maxResults defaults to 50; maxDepth and maxBytes are optional scan budgets.",
            json!({
                "path": {"type":["string","null"], "maxLength":4096},
                "query": {"type":"string"},
                "maxDepth": {"type":["integer","null"], "minimum":0},
                "maxResults": {"type":["integer","null"], "minimum":1},
                "maxBytes": {"type":["integer","null"], "minimum":0}
            }),
            &["query"],
        ),
        FsToolKind::ReadFile => object(
            "Read one bounded UTF-8 page from a file up to 128 MiB. Start at a byte offset (default 0) or at startLine (1-based). endLine is inclusive. While truncated, continue with offset=nextOffset and keep the same endLine. Set lineNumbers to also get each line of the page with the number it has in the file; content and nextOffset stay as they are.",
            json!({
                "path": bounded_string(4096),
                "offset": { "type": "integer", "minimum": 0, "maximum": 134217728 },
                "startLine": { "type": "integer", "minimum": 1 },
                "endLine": { "type": "integer", "minimum": 1 },
                "maxBytes": { "type": "integer", "minimum": 4, "maximum": 262144 },
                "lineNumbers": { "type": "boolean" }
            }),
            &["path"],
        ),
        FsToolKind::ApplyPatch => object(
            "Create, rewrite, rename, and delete files. This is the only tool that writes files; prefer it over shell commands that would write. The patch must use the *** Begin Patch / *** End Patch envelope and Add File, Delete File, or Update File sections. Add File with no '+' lines creates an empty file. Add File and Move to automatically create missing parent directories. Paths may be relative to the workspace or absolute; a path outside the workspace is written through the same approval flow as every other mutation.",
            json!({
                "patch": { "type": "string", "minLength": 1 }
            }),
            &["patch"],
        ),
        FsToolKind::MovePath => object(
            "Move one resolved file or directory to a non-existing target after exact approval.",
            json!({
                "source": bounded_string(4096),
                "destination": bounded_string(4096)
            }),
            &["source", "destination"],
        ),
        FsToolKind::DeletePath => object(
            "Delete one resolved file or directory after exact approval; recursive intent must be explicit.",
            json!({
                "path": bounded_string(4096),
                "recursive": { "type": "boolean" }
            }),
            &["path", "recursive"],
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
