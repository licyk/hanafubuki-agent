use super::*;
use crate::patch::ParsedPatch;

pub(super) struct PreparedPatch {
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
    if let Some(id) = environment.filter(|id| id != "local") {
        return Err(WorkspaceFsError::InvalidRequest(format!(
            "unknown patch environment {id}"
        )));
    }
    let mut claimed_paths = HashSet::new();
    let mut external_paths = Vec::new();
    let mut changes = Vec::with_capacity(hunks.len());
    for hunk in hunks {
        let (path, move_to) = hunk.paths();
        let primary = policy.requested_path(&patch_path_text(path)?)?;
        if !claimed_paths.insert(PathKey::of(&primary)) {
            return Err(WorkspaceFsError::InvalidRequest(format!(
                "multiple operations target {}",
                primary.display()
            )));
        }
        let mut prepare_path = |path: &Path| {
            let target = resolve_patch_target(policy, path)?;
            note_external_path(policy, path, target_resolved(&target), &mut external_paths);
            Ok::<_, WorkspaceFsError>(target)
        };
        let source = prepare_path(path)?;
        let destination = move_to.map(prepare_path).transpose()?;
        let source_sha256 = match &hunk {
            PatchHunk::Add { .. } => None,
            PatchHunk::Delete { .. } | PatchHunk::Update { .. } => {
                let text = read_patch_text(&source)?;
                if let PatchHunk::Update { chunks, .. } = &hunk {
                    let label = patch_path_label(path, target_resolved(&source).native_text());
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
    // The resolved external paths are collected above for the approval action:
    // a patch that leaves the workspace is classified and reviewed there, with
    // the exact paths frozen into the action's canonical form, summary, and
    // risk. The parser no longer demands an envelope declaration; elevation is
    // decided by the approval channel, not by patch grammar.
    external_paths.sort();
    external_paths.dedup();
    Ok(PreparedPatch {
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

pub(crate) fn read_patch_text(target: &TargetPlan) -> Result<String, WorkspaceFsError> {
    let file = target_resolved(target);
    fs::read_to_string(file.system()).map_err(|error| {
        WorkspaceFsError::Io(format!("read patch source {}: {error}", file.native_text()))
    })
}

fn patch_path_text(path: &Path) -> Result<String, WorkspaceFsError> {
    path.to_str()
        .map(str::to_owned)
        .ok_or_else(|| WorkspaceFsError::InvalidRequest("patch path is not valid UTF-8".into()))
}

pub(crate) fn resolve_patch_target(
    policy: &WorkspaceFsPolicy,
    path: &Path,
) -> Result<TargetPlan, WorkspaceFsError> {
    resolve_target(policy, &patch_path_text(path)?, true)
}
