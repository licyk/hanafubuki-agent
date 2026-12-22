//! The model's filesystem tool arguments, validated into domain requests.

use hanafubuki_agent_contracts::object_arguments;
use hanafubuki_agent_contracts::tools::arguments::{
    clamped_usize, optional_bool, optional_u64, required_bounded_string, ArgumentNotes,
};
use hanafubuki_agent_contracts::ToolCallValidationError;
use hanafubuki_agent_workspace_fs::{
    ApplyPatchRequest, ReadFileRequest, ReadFileStart, WorkspaceFsRequest,
};
use serde_json::Value;

use crate::tool::FsToolKind;

/// The bounds of the limit arguments, as the schemas in `specs.rs` state
/// them. A limit the model omits takes the default here; one out of range is
/// clamped into these bounds (never past them) and the result says so.
const MAX_READ_OFFSET: usize = 128 * 1024 * 1024;
const MAX_READ_BYTES: usize = 256 * 1024;

/// Parses a call into its domain request and the notes on how its limits
/// were adjusted. Unknown keys are ignored: path resolution and approval are
/// the domain's, so no argument can hand in a pre-approved or pre-resolved
/// target, whatever the model adds.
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
        FsToolKind::ReadFile => WorkspaceFsRequest::ReadFile(ReadFileRequest {
            path: required_bounded_string(arguments, "path", 4096)?,
            start: match optional_u64(arguments, "startLine", 1, u64::MAX)? {
                Some(_)
                    if arguments
                        .get("offset")
                        .is_some_and(|value| !value.is_null()) =>
                {
                    return Err(ToolCallValidationError::InvalidArgumentAt {
                        path: "offset".into(),
                        reason: "use either offset or startLine".into(),
                    });
                }
                Some(line) => ReadFileStart::Line(line),
                None => ReadFileStart::Offset(clamped_usize(
                    arguments,
                    "offset",
                    0,
                    MAX_READ_OFFSET,
                    0,
                    &mut notes,
                )?),
            },
            end_line: optional_u64(arguments, "endLine", 1, u64::MAX)?,
            max_bytes: clamped_usize(
                arguments,
                "maxBytes",
                4,
                MAX_READ_BYTES,
                64 * 1024,
                &mut notes,
            )?,
            line_numbers: optional_bool(arguments, "lineNumbers")?.unwrap_or(false),
        }),
        FsToolKind::ApplyPatch => apply_patch(raw)?,
    };
    Ok((request, notes))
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
