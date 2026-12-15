use super::*;
use crate::patch::ParsedPatch;
use std::collections::HashMap;

enum Claim {
    Deleted,
    Replaced,
    Other,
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
    let mut claimed_paths = HashMap::new();
    let mut external_paths = Vec::new();
    let mut changes = Vec::with_capacity(hunks.len());
    for hunk in hunks {
        let (path, move_to) = hunk.paths();
        let mut prepare_path = |path: &Path| {
            let target = patch_operand(policy, path, true)?;
            for resolved in target.policy_paths() {
                note_external_path(policy, path, resolved, &mut external_paths);
            }
            Ok::<_, WorkspaceFsError>(target)
        };
        let source = prepare_path(path)?;
        // Delete unlinks the entry, including when it is a symlink. A
        // subsequent Add recreates that name, not its former referent.
        let key = source.entry.key();
        let claim = match (claimed_paths.get(key), &hunk) {
            (None, PatchHunk::Delete { .. }) => Claim::Deleted,
            (None, _) => Claim::Other,
            (Some(Claim::Deleted), PatchHunk::Add { .. }) => Claim::Replaced,
            _ => return Err(conflict(&source.entry)),
        };
        claimed_paths.insert(key.clone(), claim);
        let destination = move_to.map(prepare_path).transpose()?;
        if let Some(target) = &destination {
            source.check_move_to(target)?;
        }
        let source_sha256 = match &hunk {
            PatchHunk::Add { .. } => None,
            PatchHunk::Delete { .. } | PatchHunk::Update { .. } => {
                let text = read_patch_text(&source)?;
                if let PatchHunk::Update { chunks, .. } = &hunk {
                    let label = patch_path_label(path, source.resolved().native_text());
                    derive_updated_content(&text, &label, chunks)?;
                }
                Some(sha256_hex(text.as_bytes()))
            }
        };
        changes.push(PatchFilePlan {
            hunk,
            source,
            destination,
            source_sha256,
        });
    }
    // A move into a replacement would overwrite either the approved
    // original or the new contents. Other ordered move chains stay valid.
    for dest in changes
        .iter()
        .filter_map(|change| change.destination.as_ref())
    {
        if matches!(claimed_paths.get(dest.entry.key()), Some(Claim::Replaced)) {
            return Err(conflict(&dest.entry));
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
        file_count: claimed_paths.len(),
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

fn conflict(path: &ResolvedPath) -> WorkspaceFsError {
    WorkspaceFsError::InvalidRequest(format!("multiple operations target {}", path.native_text()))
}
