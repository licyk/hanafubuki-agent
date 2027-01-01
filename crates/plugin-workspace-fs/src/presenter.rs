//! How an interface shows the filesystem tools' calls: the path each acts
//! on, and what it read or changed. A patch is read by the parser that
//! applies it, so a rejected patch shows as the tool read it.

use hanafubuki_agent_contracts::{structured_output, AgentToolDisplay, AgentToolPresenter};
use hanafubuki_agent_tool_contracts::{ToolOutput, ToolOutputContent};
use hanafubuki_agent_workspace_fs::{preview_patch, PatchPreview};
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
        if let Some(structured) = structured_output(output) {
            return present_structured_read(structured);
        }
        let rendered = output
            .content
            .iter()
            .filter_map(|item| match item {
                ToolOutputContent::Text { text } if !text.starts_with("Argument notes:") => {
                    Some(text.as_str())
                }
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n");
        let body = crate::read_view::parse_model_text(&rendered)?;
        Some(AgentToolDisplay::FileRead {
            path: text(arguments, "path")?.to_string(),
            start_line: body.start_line,
            text: body.text,
            truncated: body.truncated,
        })
    }
}

/// A `FileReadResult` of this build, or one recorded by an earlier build
/// whose `content` was the unnumbered byte page. Anything unreadable
/// returns `None` so the fallback display takes it.
fn present_structured_read(value: &Value) -> Option<AgentToolDisplay> {
    let object = value.as_object()?;
    if object.get("type")?.as_str()? != "file_read" {
        return None;
    }
    let path = object.get("path")?.as_str()?.to_string();
    let truncated = object
        .get("truncated")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if let Some(content) = object.get("content").and_then(Value::as_str) {
        let start_line = object
            .get("startLine")
            .and_then(Value::as_u64)
            .or_else(|| (object.get("offset").and_then(Value::as_u64) == Some(0)).then_some(1));
        return Some(AgentToolDisplay::FileRead {
            path,
            start_line,
            text: content.to_string(),
            truncated,
        });
    }
    if let Some(lines) = object.get("lines").and_then(Value::as_array) {
        let offset = object.get("offset")?.as_u64()?;
        let body = lines
            .iter()
            .map(|line| line.get("text").and_then(Value::as_str))
            .collect::<Option<Vec<_>>>()?
            .join("\n");
        return Some(AgentToolDisplay::FileRead {
            path,
            start_line: Some(offset.max(1)),
            text: body,
            truncated,
        });
    }
    None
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
