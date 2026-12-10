use super::*;
use crate::patch::{derive_updated_content, PatchHunk};
use crate::resolver::{read_patch_text, resolve_patch_target};
use std::path::Path;

impl WorkspaceFsService {
    pub(super) fn apply_patch(
        &self,
        changes: Vec<PatchFilePlan>,
        cancellation: &CancellationToken,
    ) -> Result<WorkspaceFsResult, WorkspaceFsError> {
        let policy = self.policy();
        let mut result = PatchMutationResult::default();
        for change in changes {
            check_cancel(cancellation)?;
            let (path, move_to) = change.hunk.paths();
            let source = current_target(&policy, path, &change.source)?;
            let source_name = target_resolved(&source).native_text().to_owned();
            let mut starts = Vec::new();
            match &change.hunk {
                PatchHunk::Add { content, .. } => {
                    self.write_patch_target(source, content, cancellation)?;
                    result.added.push(source_name);
                }
                PatchHunk::Delete { .. } => {
                    self.delete_patch_target(source, cancellation)?;
                    result.deleted.push(source_name);
                }
                PatchHunk::Update { chunks, .. } => {
                    let text = read_patch_text(&source)?;
                    let updated = derive_updated_content(&text, &source_name, chunks)?;
                    starts = updated.hunk_starts;
                    if let Some((move_to, approved)) = move_to.zip(change.destination.as_ref()) {
                        let target = current_target(&policy, move_to, approved)?;
                        let destination = target_resolved(&target).native_text().to_owned();
                        self.write_patch_target(target, &updated.text, cancellation)?;
                        self.delete_patch_target(source, cancellation)?;
                        result.modified.push(destination);
                    } else {
                        self.write_patch_target(source, &updated.text, cancellation)?;
                        result.modified.push(source_name);
                    }
                }
            }
            result.hunk_starts.push(starts);
        }
        Ok(WorkspaceFsResult::PatchApplied(result))
    }

    fn write_patch_target(
        &self,
        target: TargetPlan,
        text: &str,
        cancellation: &CancellationToken,
    ) -> Result<(), WorkspaceFsError> {
        let target = create_patch_parents(target, cancellation)?;
        self.write_file(
            target,
            text.as_bytes().to_vec(),
            sha256_hex(text.as_bytes()),
            true,
            true,
            cancellation,
        )?;
        Ok(())
    }

    fn delete_patch_target(
        &self,
        target: TargetPlan,
        cancellation: &CancellationToken,
    ) -> Result<(), WorkspaceFsError> {
        let TargetPlan::Existing(source) = target else {
            return Err(WorkspaceFsError::PathChanged);
        };
        self.delete_path(source, false, cancellation)?;
        Ok(())
    }
}

fn current_target(
    policy: &WorkspaceFsPolicy,
    path: &Path,
    approved: &TargetPlan,
) -> Result<TargetPlan, WorkspaceFsError> {
    let current = resolve_patch_target(policy, path)?;
    if target_resolved(&current) != target_resolved(approved) {
        return Err(WorkspaceFsError::PathChanged);
    }
    Ok(current)
}

fn create_patch_parents(
    target: TargetPlan,
    cancellation: &CancellationToken,
) -> Result<TargetPlan, WorkspaceFsError> {
    let TargetPlan::Missing(mut path) = target else {
        return Ok(target);
    };
    revalidate_missing_after_staging(&path)?;
    let relative = path
        .target
        .native()
        .strip_prefix(path.parent.resolved.native())
        .map_err(|_| WorkspaceFsError::PathChanged)?;
    let mut components = relative.components();
    components.next_back();
    let mut parent = path.parent.resolved.clone();
    for component in components {
        check_cancel(cancellation)?;
        let expected = ResolvedPath::resolve_child(&parent, component.as_os_str())
            .map_err(|error| WorkspaceFsError::Resolution(error.to_string()))?;
        match fs::create_dir(expected.system()) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(WorkspaceFsError::Io(error.to_string())),
        }
        parent =
            ResolvedPath::resolve(expected.native()).map_err(|_| WorkspaceFsError::PathChanged)?;
        if parent != expected || !parent.system().is_dir() {
            return Err(WorkspaceFsError::PathChanged);
        }
    }
    path.parent = ExistingPathPlan {
        identity: crate::resolver::identity(&parent)?,
        resolved: parent,
    };
    Ok(TargetPlan::Missing(path))
}
