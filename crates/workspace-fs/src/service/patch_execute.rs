use super::*;
use crate::patch::{derive_updated_content, parse_patch, PatchHunk};
use crate::resolver::{patch_operand, read_patch_text, PatchOperand};
use hanafubuki_agent_foundation::paths::PathKey;
use std::{collections::HashSet, io::Write, path::Path};

impl WorkspaceFsService {
    pub(super) fn apply_patch(
        &self,
        changes: Vec<PatchFilePlan>,
        cancellation: &CancellationToken,
    ) -> Result<WorkspaceFsResult, WorkspaceFsError> {
        self.run_patch(
            changes.iter().map(|change| (&change.hunk, Some(change))),
            cancellation,
        )
        .map(WorkspaceFsResult::PatchApplied)
    }

    /// Applies a standalone patch in order, without the Agent's admission pass.
    pub fn apply_standalone_patch(
        &self,
        patch: &str,
        cancellation: &CancellationToken,
    ) -> Result<PatchMutationResult, WorkspaceFsError> {
        let parsed = parse_patch(patch)?;
        self.run_patch(parsed.hunks.iter().map(|hunk| (hunk, None)), cancellation)
    }

    fn run_patch<'a>(
        &self,
        hunks: impl Iterator<Item = (&'a PatchHunk, Option<&'a PatchFilePlan>)>,
        cancellation: &CancellationToken,
    ) -> Result<PatchMutationResult, WorkspaceFsError> {
        let policy = self.policy();
        let mut applied = PatchMutationResult::default();
        let mut touched = HashSet::new();
        for (hunk, approved) in hunks {
            let result = check_cancel(cancellation).and_then(|()| {
                self.apply_hunk(
                    &policy,
                    hunk,
                    approved,
                    cancellation,
                    &mut applied,
                    &mut touched,
                )
            });
            if let Err(error) = result {
                if applied.inexact || !applied.changes.is_empty() {
                    return Err(WorkspaceFsError::PatchFailed {
                        reason: error.to_string(),
                        applied: Box::new(applied),
                    });
                }
                return Err(error);
            }
        }
        Ok(applied)
    }

    fn apply_hunk(
        &self,
        policy: &WorkspaceFsPolicy,
        hunk: &PatchHunk,
        approved: Option<&PatchFilePlan>,
        cancellation: &CancellationToken,
        applied: &mut PatchMutationResult,
        touched: &mut HashSet<PathKey>,
    ) -> Result<(), WorkspaceFsError> {
        let (path, move_to) = hunk.paths();
        let source = current_operand(
            policy,
            path,
            approved.map(|p| &p.source),
            self.follow_patch_links,
            touched,
        )?;
        let label = |path: &Path, op: &PatchOperand| {
            if approved.is_some() {
                op.entry.native_text().to_owned()
            } else {
                path.to_string_lossy().into_owned()
            }
        };
        let name = label(path, &source);
        let mut starts = Vec::new();
        match hunk {
            PatchHunk::Add { content, .. } => {
                let before = optional_text(&source, applied);
                self.write_patch(&source, content, cancellation, applied)?;
                applied.changes.push(AppliedPatchChange {
                    path: name.clone(),
                    moved_to: None,
                    before,
                    after: Some(content.clone()),
                    overwritten: None,
                });
                applied.added.push(name);
            }
            PatchHunk::Delete { .. } => {
                let before = optional_text(&source, applied);
                remove_entry(&source, "delete", before.as_deref(), applied)?;
                applied.changes.push(AppliedPatchChange {
                    path: name.clone(),
                    moved_to: None,
                    before,
                    after: None,
                    overwritten: None,
                });
                applied.deleted.push(name);
            }
            PatchHunk::Update { chunks, .. } => {
                let before = read_patch_text(&source)?;
                applied.inexact |= source.entry != *source.resolved();
                let updated = derive_updated_content(&before, &name, chunks)?;
                starts = updated.hunk_starts;
                let (moved_to, overwritten) = if let Some(move_to) = move_to {
                    let destination = current_operand(
                        policy,
                        move_to,
                        approved.and_then(|p| p.destination.as_ref()),
                        self.follow_patch_links,
                        touched,
                    )?;
                    source.check_move_to(&destination)?;
                    let dest_name = label(move_to, &destination);
                    let overwritten = optional_text(&destination, applied);
                    self.write_patch(&destination, &updated.text, cancellation, applied)?;
                    if let Err(error) = check_cancel(cancellation).and_then(|()| {
                        remove_entry(&source, "remove move source", Some(&before), applied)
                    }) {
                        applied.added.push(dest_name.clone());
                        applied.changes.push(AppliedPatchChange {
                            path: dest_name,
                            moved_to: None,
                            before: overwritten,
                            after: Some(updated.text),
                            overwritten: None,
                        });
                        applied.hunk_starts.push(Vec::new());
                        return Err(error);
                    }
                    if approved.is_some() {
                        touched.extend(destination.policy_paths().map(|path| path.key().clone()));
                    }
                    (Some(dest_name), overwritten)
                } else {
                    self.write_patch(&source, &updated.text, cancellation, applied)?;
                    (None, None)
                };
                applied
                    .modified
                    .push(moved_to.as_ref().unwrap_or(&name).clone());
                applied.changes.push(AppliedPatchChange {
                    path: name,
                    moved_to,
                    before: Some(before),
                    after: Some(updated.text),
                    overwritten,
                });
            }
        }
        if approved.is_some() {
            touched.extend(source.policy_paths().map(|path| path.key().clone()));
        }
        applied.hunk_starts.push(starts);
        Ok(())
    }

    fn write_patch(
        &self,
        target: &PatchOperand,
        text: &str,
        cancellation: &CancellationToken,
        applied: &mut PatchMutationResult,
    ) -> Result<(), WorkspaceFsError> {
        check_cancel(cancellation)?;
        let path = target.resolved().system();
        let previous_exactness = applied.inexact;
        if let TargetPlan::Missing(missing) = &target.target {
            revalidate_missing_after_staging(missing)?;
            if let Some(parent) = path.parent() {
                let created = !parent.is_dir();
                fs::create_dir_all(parent).map_err(|e| {
                    applied.inexact = true;
                    io_error("create parent", target, e)
                })?;
                // A later failure may leave the new directories on disk.
                if created {
                    applied.inexact = true;
                }
            }
        }
        self.publish_hook
            .before_publish(path, path)
            .map_err(WorkspaceFsError::Io)?;
        check_cancel(cancellation)?;
        match &target.target {
            TargetPlan::Existing(file) => revalidate_existing(file)?,
            TargetPlan::Missing(file) => revalidate_missing_after_staging(file)?,
        }
        let live = patch_operand(
            &self.policy(),
            target.entry.native(),
            self.follow_patch_links,
        )?;
        if live.resolved() != target.resolved() || live.entry != target.entry {
            return Err(WorkspaceFsError::PathChanged);
        }
        let result = (|| {
            let mut file = fs::OpenOptions::new()
                .write(true)
                .create_new(matches!(target.target, TargetPlan::Missing(_)))
                .truncate(true)
                .open(path)?;
            for chunk in text.as_bytes().chunks(IO_CHUNK_BYTES) {
                check_cancel(cancellation).map_err(std::io::Error::other)?;
                file.write_all(chunk)?;
                self.publish_hook
                    .after_write_chunk(path, chunk.len())
                    .map_err(std::io::Error::other)?;
            }
            file.flush()
        })();
        if result.is_ok() {
            applied.inexact = previous_exactness;
        }
        result.map_err(|e| {
            applied.inexact = true;
            io_error("write", target, e)
        })
    }
}

fn current_operand(
    policy: &WorkspaceFsPolicy,
    path: &Path,
    approved: Option<&PatchOperand>,
    follow_links: bool,
    touched: &HashSet<PathKey>,
) -> Result<PatchOperand, WorkspaceFsError> {
    let current = patch_operand(policy, path, follow_links)?;
    if approved.is_some_and(|p| {
        let untouched = !p.policy_paths().any(|path| touched.contains(path.key()));
        let same_object = match (&p.target, &current.target) {
            (TargetPlan::Existing(old), TargetPlan::Existing(now)) => {
                old.identity.platform_identity_a == now.identity.platform_identity_a
                    && old.identity.platform_identity_b == now.identity.platform_identity_b
            }
            (TargetPlan::Missing(_), TargetPlan::Missing(_)) => true,
            _ => false,
        };
        (untouched && (!same_object || p.resolved() != current.resolved()))
            || p.entry != current.entry
            || !p
                .policy_paths()
                .any(|location| location == current.resolved())
    }) {
        return Err(WorkspaceFsError::PathChanged);
    }
    Ok(current)
}

fn optional_text(target: &PatchOperand, applied: &mut PatchMutationResult) -> Option<String> {
    applied.inexact |= target.entry != *target.resolved();
    if matches!(target.target, TargetPlan::Missing(_)) {
        return None;
    }
    read_patch_text(target)
        .map_err(|_| {
            applied.inexact = true;
        })
        .ok()
}

fn io_error(operation: &str, target: &PatchOperand, error: std::io::Error) -> WorkspaceFsError {
    WorkspaceFsError::Io(format!(
        "{operation} {}: {error}",
        target.entry.native_text()
    ))
}

fn remove_entry(
    target: &PatchOperand,
    operation: &str,
    expected: Option<&str>,
    applied: &mut PatchMutationResult,
) -> Result<(), WorkspaceFsError> {
    let result = (|| {
        let metadata = fs::metadata(target.entry.system())?;
        if metadata.is_dir() {
            return Err(std::io::Error::from(std::io::ErrorKind::IsADirectory));
        }
        // A move may already have written its destination, even when both names share an inode.
        if let TargetPlan::Existing(original) = &target.target {
            let live = identity_from_metadata(target.resolved(), &metadata)
                .map_err(std::io::Error::other)?;
            if (live.platform_identity_a, live.platform_identity_b)
                != (
                    original.identity.platform_identity_a,
                    original.identity.platform_identity_b,
                )
            {
                return Err(std::io::Error::other(WorkspaceFsError::PathChanged));
            }
        }
        fs::remove_file(target.entry.system())
    })();
    result.map_err(|e| {
        applied.inexact |=
            expected.is_none() || read_patch_text(target).ok().as_deref() != expected;
        io_error(operation, target, e)
    })
}

#[cfg(test)]
mod tests;
