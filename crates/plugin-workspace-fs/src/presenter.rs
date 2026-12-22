//! How an interface shows the filesystem tools' calls: the path each acts
//! on, and what it read or changed. A patch is read by the parser that
//! applies it, so a rejected patch shows as the tool read it.

use hanafubuki_agent_contracts::{structured_output, AgentToolDisplay, AgentToolPresenter};
use hanafubuki_agent_tool_contracts::ToolOutput;
use hanafubuki_agent_workspace_fs::{preview_patch, PatchPreview, WorkspaceFsResult};
use serde_json::Value;

pub(crate) struct FsPresenter {
    pub(crate) streaming: bool,
}

const READ_FILE: &str = "read_file";
const APPLY_PATCH: &str = "apply_patch";

impl AgentToolPresenter for FsPresenter {
    fn tools(&self) -> &[&'static str] {
        &[READ_FILE, APPLY_PATCH]
    }

    fn streams_input(&self, tool: &str) -> bool {
        self.streaming && tool == APPLY_PATCH
    }

    fn input_preview(&self, input: &str) -> Option<AgentToolDisplay> {
        let preview = hanafubuki_agent_workspace_fs::preview_streaming_patch(input);
        (!preview.files.is_empty()).then_some(AgentToolDisplay::Patch { preview })
    }

    fn subject(&self, tool: &str, arguments: &Value) -> Option<String> {
        match tool {
            READ_FILE => text(arguments, "path").map(str::to_string),
            APPLY_PATCH => patch_subject(&preview_patch(patch(arguments)?)),
            _ => None,
        }
    }

    /// A patch shows its diff whether or not it applied; the other tools
    /// what their result says, and the fallback for an error, which is the
    /// only place a patch's failure reason reaches the interface.
    fn display(
        &self,
        tool: &str,
        arguments: &Value,
        output: &ToolOutput,
    ) -> Option<AgentToolDisplay> {
        if tool == APPLY_PATCH {
            if output.is_error {
                return None;
            }
            return Some(AgentToolDisplay::Patch {
                preview: preview_patch(patch(arguments)?),
            });
        }
        let result: WorkspaceFsResult =
            serde_json::from_value(structured_output(output)?.clone()).ok()?;
        Some(match result {
            WorkspaceFsResult::FileRead(read) => AgentToolDisplay::FileRead {
                path: read.path,
                // A read recorded before the reader counted lines knows its
                // first line's number only from the start.
                start_line: read.start_line.or((read.offset == 0).then_some(1)),
                text: read.content,
                truncated: read.truncated,
            },
            WorkspaceFsResult::FileWritten(_) | WorkspaceFsResult::PatchApplied(_) => return None,
            // The other results answer tools this plugin no longer offers.
            _ => return None,
        })
    }
}

fn text<'a>(arguments: &'a Value, key: &str) -> Option<&'a str> {
    arguments
        .get(key)?
        .as_str()
        .filter(|text| !text.trim().is_empty())
}

/// A freeform call's patch is the arguments themselves; a function call's
/// is its `patch`.
pub(crate) fn patch(arguments: &Value) -> Option<&str> {
    match arguments {
        Value::String(patch) => Some(patch),
        arguments => arguments.get("patch")?.as_str(),
    }
}

/// `src/lib.rs`, or `src/lib.rs and 2 more`.
fn patch_subject(preview: &PatchPreview) -> Option<String> {
    let first = preview.files.first()?;
    Some(match preview.named_file_count() {
        1 => first.path.clone(),
        files => format!("{} and {} more", first.path, files - 1),
    })
}

#[cfg(test)]
mod tests;
