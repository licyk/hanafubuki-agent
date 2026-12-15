//! The typed patch display shared by approval, tool output and clients.
use crate::paths::{normalize_path, PathKey};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::PathBuf;

/// A patch read as per-file diffs (`apply_patch`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentPatchPreview {
    pub files: Vec<AgentPatchFile>,
    /// A parsing or execution failure. Files accompanying a failure already committed.
    pub error: Option<String>,
}

impl AgentPatchPreview {
    /// Count file names without looking up any targets. A delete and an
    /// add keep separate diff rows and hunk positions for the same name.
    /// Admission counts resolved entries on the machine doing the write.
    pub fn named_file_count(&self) -> usize {
        if self.files.len() < 2
            || !self
                .files
                .iter()
                .any(|file| file.operation == AgentPatchOperation::Delete)
        {
            return self.files.len();
        }
        self.files
            .iter()
            .map(|file| {
                let path = normalize_path(PathBuf::from(&file.path))
                    .unwrap_or_else(|_| PathBuf::from(&file.path));
                PathKey::of(&path)
            })
            .collect::<HashSet<_>>()
            .len()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentPatchFile {
    pub operation: AgentPatchOperation,
    /// The path as the patch wrote it.
    pub path: String,
    pub moved_to: Option<String>,
    pub lines: Vec<AgentPatchLine>,
    pub added: usize,
    pub removed: usize,
    /// Lines left out past the preview's cap.
    pub omitted_lines: usize,
    /// Where each chunk (each [`AgentPatchLineKind::Hunk`] line) of an
    /// updated file landed, when the patch applied and its applier said
    /// in the execution receipt; empty otherwise.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hunk_starts: Vec<AgentPatchHunkStart>,
}

/// An updated file's chunk's first line, from 1: in the file before the
/// patch (a removed line's number) and after it (an added or kept line's).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentPatchHunkStart {
    pub old_line: u64,
    pub new_line: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentPatchOperation {
    Add,
    Update,
    Delete,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentPatchLine {
    pub kind: AgentPatchLineKind,
    /// Without its diff marker.
    pub text: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentPatchLineKind {
    Added,
    Removed,
    Context,
    /// A `@@` chunk header, with any context text it carries.
    Hunk,
    /// A structural note from the patch, such as end-of-file.
    Marker,
}
