use super::paths::target_path_text;
use super::{PatchFilePlan, PathIdentity, TargetPlan, WorkspaceOperationPlan};
use crate::model::{ExternalPathReport, WorkspaceFsError};
use serde::Serialize;
use sha2::{Digest, Sha256};

#[derive(Serialize)]
#[serde(
    tag = "operation",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub(super) enum CanonicalFileAction<'a> {
    ListDirectory {
        root: &'a PathIdentity,
        max_depth: usize,
        max_entries: usize,
    },
    SearchText {
        root: &'a PathIdentity,
        query: &'a str,
        max_depth: Option<usize>,
        max_results: usize,
        max_bytes: Option<u64>,
    },
    ReadFile {
        file: &'a PathIdentity,
        #[serde(flatten)]
        start: crate::ReadFileStart,
        #[serde(skip_serializing_if = "Option::is_none")]
        end_line: Option<u64>,
        max_bytes: usize,
    },
    WriteFile {
        target: CanonicalTarget<'a>,
        content_sha256: &'a str,
        content_bytes: usize,
        overwrite: bool,
    },
    ApplyPatch {
        patch_sha256: &'a str,
        changes: Vec<CanonicalPatchChange<'a>>,
        /// Resolved out-of-workspace paths, so an approval cannot be replayed
        /// against a patch that reaches somewhere else.
        external_paths: &'a [ExternalPathReport],
    },
    MovePath {
        source: &'a PathIdentity,
        destination: CanonicalMissingTarget<'a>,
    },
    DeletePath {
        target: &'a PathIdentity,
        recursive: bool,
    },
}

#[derive(Serialize)]
pub(super) struct CanonicalPatchChange<'a> {
    entry_digest: String,
    destination_entry_digest: Option<String>,
    source: CanonicalTarget<'a>,
    destination: Option<CanonicalTarget<'a>>,
    source_sha256: Option<&'a str>,
}

#[derive(Serialize)]
#[serde(
    tag = "state",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub(super) enum CanonicalTarget<'a> {
    Existing(&'a PathIdentity),
    Missing(CanonicalMissingTarget<'a>),
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct CanonicalMissingTarget<'a> {
    pub(super) path_digest: String,
    pub(super) parent: &'a PathIdentity,
}

/// Paths shown on the approval card. Always the interchange form: whoever
/// approves this has to recognise the location.
pub(super) fn operation_policy_paths(plan: &WorkspaceOperationPlan) -> Vec<String> {
    match plan {
        WorkspaceOperationPlan::ListDirectory { root, .. }
        | WorkspaceOperationPlan::SearchText { root, .. } => {
            vec![root.identity.path.clone()]
        }
        WorkspaceOperationPlan::ReadFile { file, .. } => vec![file.identity.path.clone()],
        WorkspaceOperationPlan::ApplyPatch { changes } => {
            changes.iter().flat_map(patch_policy_paths).collect()
        }
        WorkspaceOperationPlan::WriteFile { target, .. } => {
            vec![target_path_text(target).to_string()]
        }
        WorkspaceOperationPlan::MovePath {
            source,
            destination,
        } => vec![
            source.identity.path.clone(),
            destination.target.native_text().to_string(),
        ],
        WorkspaceOperationPlan::DeletePath { target, .. } => {
            vec![target.identity.path.clone()]
        }
    }
}

pub(super) fn canonical_patch_change(change: &PatchFilePlan) -> CanonicalPatchChange<'_> {
    CanonicalPatchChange {
        entry_digest: sha256_hex(&change.source.entry.key().digest_bytes()),
        destination_entry_digest: change
            .destination
            .as_ref()
            .map(|p| sha256_hex(&p.entry.key().digest_bytes())),
        source: canonical_target(&change.source.target),
        destination: change
            .destination
            .as_ref()
            .map(|p| canonical_target(&p.target)),
        source_sha256: change.source_sha256.as_deref(),
    }
}

fn patch_policy_paths(change: &PatchFilePlan) -> impl Iterator<Item = String> + '_ {
    std::iter::once(&change.source)
        .chain(change.destination.as_ref())
        .flat_map(|p| p.policy_paths())
        .map(|path| path.native_text().to_owned())
}

pub(super) fn canonical_target(target: &TargetPlan) -> CanonicalTarget<'_> {
    match target {
        TargetPlan::Existing(path) => CanonicalTarget::Existing(&path.identity),
        TargetPlan::Missing(path) => CanonicalTarget::Missing(CanonicalMissingTarget {
            path_digest: sha256_hex(&path.target.key().digest_bytes()),
            parent: &path.parent.identity,
        }),
    }
}

pub(super) fn serialize_action(
    action: &CanonicalFileAction<'_>,
) -> Result<Vec<u8>, WorkspaceFsError> {
    serde_json::to_vec(action).map_err(|error| WorkspaceFsError::Resolution(error.to_string()))
}

pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut output = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write;
        write!(&mut output, "{byte:02x}").expect("write to string");
    }
    output
}
