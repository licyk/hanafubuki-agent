use super::*;
use crate::patch::ParsedPatch;
use std::{borrow::Cow, collections::HashMap};

enum PatchFileState<'a> {
    Present(Cow<'a, str>),
    Deleted,
}

pub(super) struct PreparedPatch {
    pub(super) file_count: usize,
    pub(super) changes: Vec<PatchFilePlan>,
    /// Resolved paths this patch touches that lie outside the workspace. Empty
    /// for an ordinary in-workspace patch.
    pub(super) external_paths: Vec<ExternalPathReport>,
}

pub(super) fn prepare_patch_changes(
    policy: &WorkspaceFsPolicy,
    patch: &str,
) -> Result<PreparedPatch, WorkspaceFsError> {
    let ParsedPatch { environment, hunks } = parse_patch(patch)?;
    if let Some(id) = environment.filter(|id| id != &policy.patch_environment) {
        return Err(WorkspaceFsError::InvalidRequest(format!(
            "unknown patch environment {id}"
        )));
    }
    let mut last_use = HashMap::new();
    let mut external_paths = Vec::new();
    let mut changes = Vec::with_capacity(hunks.len());
    for (index, hunk) in hunks.into_iter().enumerate() {
        let (path, move_to) = hunk.paths();
        let mut prepare_path = |path: &Path| {
            let target = patch_operand(policy, path, true)?;
            for resolved in target.policy_paths() {
                last_use.insert(resolved.key().clone(), index);
                note_external_path(policy, path, resolved, &mut external_paths);
            }
            Ok::<_, WorkspaceFsError>(target)
        };
        let source = prepare_path(path)?;
        let destination = move_to.map(prepare_path).transpose()?;
        if let Some(target) = &destination {
            source.check_move_to(target)?;
        }
        changes.push(PatchFilePlan {
            hunk,
            source,
            destination,
            source_sha256: None,
        });
    }
    // Drop staged text as soon as no later source or move destination can
    // refer to it, including through a link with another directory entry.
    let mut files = HashMap::new();
    for (index, change) in changes.iter_mut().enumerate() {
        change.source_sha256 = stage_change(
            &mut files,
            &change.hunk,
            &change.source,
            change.destination.as_ref(),
        )?;
        for path in std::iter::once(&change.source)
            .chain(change.destination.as_ref())
            .flat_map(PatchOperand::policy_paths)
        {
            if last_use[path.key()] == index {
                files.remove(path.key());
            }
        }
    }
    // The resolved external paths are collected above for the approval action:
    // a patch that leaves the workspace is classified and reviewed there, with
    // the exact paths frozen into the action's canonical form, summary, and
    // risk. The parser no longer demands an envelope declaration; elevation is
    // decided by the approval channel, not by patch grammar.
    external_paths.sort();
    external_paths.dedup();
    Ok(PreparedPatch {
        file_count: changes
            .iter()
            .map(|change| change.source.entry.key())
            .collect::<HashSet<_>>()
            .len(),
        changes,
        external_paths,
    })
}

/// Record a resolved path that lies outside the workspace root.
///
/// Containment is decided on path identity, not on the text of either side, so
/// a workspace spelled `\\?\E:\ws` still contains a request spelled `E:\WS\x`.
fn note_external_path(
    policy: &WorkspaceFsPolicy,
    requested: &Path,
    resolved: &ResolvedPath,
    external: &mut Vec<ExternalPathReport>,
) {
    if !policy.is_within_workspace(resolved) {
        external.push(ExternalPathReport {
            requested: requested.to_string_lossy().into_owned(),
            resolved: resolved.native_text().to_string(),
        });
    }
}

/// Render a patch target for a diagnostic, naming the model's own spelling
/// whenever it differs from where the text resolved.
fn patch_path_label(requested: &Path, resolved: &str) -> String {
    let requested = requested.to_string_lossy();
    if requested == resolved {
        resolved.to_string()
    } else {
        format!("{resolved} (written as {requested})")
    }
}

pub(crate) fn read_patch_text(target: &PatchOperand) -> Result<String, WorkspaceFsError> {
    let file = target.resolved();
    fs::read_to_string(file.system()).map_err(|error| {
        WorkspaceFsError::Io(format!("read patch source {}: {error}", file.native_text()))
    })
}

// Writes follow the original link until a delete or move unlinks that
// name. A subsequent Add then creates an independent directory entry.
fn content_key<'a>(
    files: &HashMap<PathKey, PatchFileState<'_>>,
    operand: &'a PatchOperand,
) -> &'a PathKey {
    if files.contains_key(operand.entry.key()) {
        operand.entry.key()
    } else {
        operand.resolved().key()
    }
}

fn stage_change<'a>(
    files: &mut HashMap<PathKey, PatchFileState<'a>>,
    hunk: &'a PatchHunk,
    source: &PatchOperand,
    destination: Option<&PatchOperand>,
) -> Result<Option<String>, WorkspaceFsError> {
    // Only bytes read from disk belong in the original-content digest.
    // The patch hash already binds all the intermediate versions.
    let mut source_sha256 = None;
    let next = match hunk {
        PatchHunk::Add { content, .. } => Some(Cow::Borrowed(content.as_str())),
        PatchHunk::Delete { path } | PatchHunk::Update { path, .. } => {
            let original;
            let text = match files.get(content_key(files, source)) {
                Some(PatchFileState::Present(text)) => text.as_ref(),
                Some(PatchFileState::Deleted) => {
                    return Err(WorkspaceFsError::PathMissing(
                        source.entry.native_text().to_owned(),
                    ));
                }
                None => {
                    original = read_patch_text(source)?;
                    source_sha256 = Some(sha256_hex(original.as_bytes()));
                    &original
                }
            };
            if let PatchHunk::Update { chunks, .. } = hunk {
                let label = patch_path_label(path, source.resolved().native_text());
                Some(Cow::Owned(
                    derive_updated_content(text, &label, chunks)?.text,
                ))
            } else {
                None
            }
        }
    };
    let target = destination.unwrap_or(source);
    if let Some(text) = next {
        files.insert(
            content_key(files, target).clone(),
            PatchFileState::Present(text),
        );
    }
    if destination.is_some() || matches!(hunk, PatchHunk::Delete { .. }) {
        files.insert(source.entry.key().clone(), PatchFileState::Deleted);
    }
    Ok(source_sha256)
}
