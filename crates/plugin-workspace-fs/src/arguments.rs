//! The model's filesystem tool arguments, validated into domain requests.

use hanafubuki_agent_contracts::object_arguments;
use hanafubuki_agent_contracts::tools::arguments::{
    clamped_u64, required_bounded_string, ArgumentNotes,
};
use hanafubuki_agent_contracts::ToolCallValidationError;
use hanafubuki_agent_workspace_fs::{
    ApplyPatchRequest, ReadFileRequest, WorkspaceFsRequest, DEFAULT_READ_LINES,
    DEFAULT_READ_PAGE_BYTES,
};
use serde_json::Value;

use crate::tool::FsToolKind;

/// The bounds of the limit arguments, as the schemas in `specs.rs` state
/// them. A limit the model omits takes the default here; one out of range is
/// clamped into these bounds (never past them) and the result says so.
const MAX_READ_LINES: u64 = 1_000_000;

/// Parses a call into its domain request and the notes on how its limits
/// were adjusted. Unknown keys are ignored: path resolution and approval are
/// the domain's, so no argument can hand in a pre-approved or pre-resolved
/// target, whatever the model adds. Arguments recorded by an earlier
/// `read_file` (`startLine`, `endLine`, `maxBytes`, `lineNumbers`) are also
/// tolerated so a replayed call never fails on its parameter names.
pub(crate) fn parse(
    kind: FsToolKind,
    raw: &Value,
) -> Result<(WorkspaceFsRequest, ArgumentNotes), ToolCallValidationError> {
    let mut notes = ArgumentNotes::default();
    let arguments = match kind {
        FsToolKind::ApplyPatch => return Ok((apply_patch(raw)?, notes)),
        _ => object_arguments(raw)?,
    };
    let request = match kind {
        FsToolKind::ReadFile => {
            let path = required_bounded_string(arguments, "path", 4096)?;
            let (offset, limit) = read_range(arguments, &mut notes)?;
            WorkspaceFsRequest::ReadFile(ReadFileRequest {
                path,
                offset,
                limit,
                max_bytes: DEFAULT_READ_PAGE_BYTES,
            })
        }
        FsToolKind::ApplyPatch => apply_patch(raw)?,
    };
    Ok((request, notes))
}

fn read_range(
    arguments: &serde_json::Map<String, Value>,
    notes: &mut ArgumentNotes,
) -> Result<(u64, u64), ToolCallValidationError> {
    let legacy_start = legacy_line(arguments.get("startLine"));
    let legacy_end = legacy_line(arguments.get("endLine"));
    if let Some(start_line) = legacy_start {
        let limit = legacy_end
            .map(|end| end.saturating_sub(start_line).saturating_add(1).max(1))
            .unwrap_or(DEFAULT_READ_LINES)
            .min(MAX_READ_LINES);
        return Ok((start_line, limit));
    }
    let offset = clamped_u64(arguments, "offset", 1, u64::MAX, 1, notes)?;
    let limit = clamped_u64(
        arguments,
        "limit",
        1,
        MAX_READ_LINES,
        DEFAULT_READ_LINES,
        notes,
    )?;
    Ok((offset, limit))
}

fn legacy_line(value: Option<&Value>) -> Option<u64> {
    value.and_then(Value::as_u64).filter(|line| *line >= 1)
}

/// `apply_patch` is a freeform tool where the provider supports one: the
/// model then sends the patch itself instead of `{"patch": ...}`.
pub(crate) fn apply_patch(
    arguments: &Value,
) -> Result<WorkspaceFsRequest, ToolCallValidationError> {
    let patch = match arguments {
        Value::String(patch) => patch.as_str(),
        Value::Object(arguments) => arguments
            .get("patch")
            .and_then(Value::as_str)
            .ok_or(ToolCallValidationError::InvalidArgument("patch"))?,
        _ => return Err(ToolCallValidationError::ArgumentsMustBeObject),
    };
    Ok(WorkspaceFsRequest::ApplyPatch(ApplyPatchRequest {
        patch: patch.to_owned(),
    }))
}

#[cfg(test)]
mod tests;
