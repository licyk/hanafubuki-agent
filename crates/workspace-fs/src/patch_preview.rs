//! A presentation projection of a Codex patch, produced by the same parser that
//! decides whether the patch may be applied.
//!
//! The interface used to carry its own patch reader. It was lenient where this
//! one is strict, so a patch the backend rejected could still render as a clean
//! diff — the user saw `+1 −1` on a file while the tool reported a mismatch,
//! with nothing on screen to explain the contradiction. One format deserves one
//! parser; this module is how the reading gets to the interface.
//!
//! Projection only. It reports what the patch *says*, never whether the paths
//! resolve, whether they are in the workspace, or whether the preimage matches
//! — those need the policy and the filesystem, and they belong to `prepare`.

use crate::patch::{parse_patch, ChunkLineKind, PatchHunk};
pub use hanafubuki_agent_foundation::patch_display::{
    AgentPatchFile as PatchPreviewFile, AgentPatchLine as PatchPreviewLine,
    AgentPatchLineKind as PatchPreviewLineKind, AgentPatchOperation as PatchPreviewOperation,
    AgentPatchPreview as PatchPreview,
};

/// Painting cap per file. The patch text itself is already bounded upstream.
pub const MAX_PREVIEW_LINES: usize = 500;

/// Read a patch into per-file diffs using the authoritative parser.
///
/// A patch this parser rejects yields an empty preview carrying the parser's
/// own message, so the interface and the tool tell the user the same story.
pub fn preview_patch(patch: &str) -> PatchPreview {
    project(parse_patch(patch))
}

/// Project only complete input lines while the final file or chunk is still arriving.
pub fn preview_streaming_patch(patch: &str) -> PatchPreview {
    project(crate::patch::parse_streaming_patch(patch))
}

fn project(parsed: Result<crate::patch::ParsedPatch, crate::WorkspaceFsError>) -> PatchPreview {
    let parsed = match parsed {
        Ok(parsed) => parsed,
        Err(error) => {
            return PatchPreview {
                files: Vec::new(),
                error: Some(error.to_string()),
            }
        }
    };

    project_hunks(parsed.hunks.iter())
}

pub(crate) fn project_hunks<'a>(hunks: impl Iterator<Item = &'a PatchHunk>) -> PatchPreview {
    let files = hunks
        .map(|hunk| match hunk {
            PatchHunk::Add { path, content } => {
                let mut file = new_file(PatchPreviewOperation::Add, path, None);
                // `content` is the reconstructed file body; every line of it is
                // an addition. An Add with no `+` lines creates an empty file,
                // and an empty body has no lines at all — splitting "" would
                // otherwise invent one blank one.
                if !content.is_empty() {
                    for line in content.strip_suffix('\n').unwrap_or(content).split('\n') {
                        push(&mut file, PatchPreviewLineKind::Added, line);
                    }
                }
                file
            }
            PatchHunk::Delete { path } => new_file(PatchPreviewOperation::Delete, path, None),
            PatchHunk::Update {
                path,
                move_to,
                chunks,
            } => {
                let mut file = new_file(
                    PatchPreviewOperation::Update,
                    path,
                    move_to
                        .as_deref()
                        .map(|path| path.to_string_lossy().into_owned()),
                );
                for chunk in chunks {
                    push(
                        &mut file,
                        PatchPreviewLineKind::Hunk,
                        chunk.context().unwrap_or(""),
                    );
                    for (kind, text) in chunk.display_lines() {
                        let kind = match kind {
                            ChunkLineKind::Added => PatchPreviewLineKind::Added,
                            ChunkLineKind::Removed => PatchPreviewLineKind::Removed,
                            ChunkLineKind::Context => PatchPreviewLineKind::Context,
                        };
                        push(&mut file, kind, text);
                    }
                    if chunk.is_end_of_file() {
                        push(&mut file, PatchPreviewLineKind::Marker, "*** End of File");
                    }
                }
                file
            }
        })
        .collect();

    PatchPreview { files, error: None }
}

fn new_file(
    operation: PatchPreviewOperation,
    path: &std::path::Path,
    moved_to: Option<String>,
) -> PatchPreviewFile {
    PatchPreviewFile {
        operation,
        path: path.to_string_lossy().into_owned(),
        moved_to,
        lines: Vec::new(),
        added: 0,
        removed: 0,
        omitted_lines: 0,
        hunk_starts: Vec::new(),
    }
}

fn push(file: &mut PatchPreviewFile, kind: PatchPreviewLineKind, text: &str) {
    match kind {
        PatchPreviewLineKind::Added => file.added += 1,
        PatchPreviewLineKind::Removed => file.removed += 1,
        _ => {}
    }
    if file.lines.len() >= MAX_PREVIEW_LINES {
        file.omitted_lines += 1;
        return;
    }
    file.lines.push(PatchPreviewLine {
        kind,
        text: text.replace('\0', "␀"),
    });
}

#[cfg(test)]
mod tests;
