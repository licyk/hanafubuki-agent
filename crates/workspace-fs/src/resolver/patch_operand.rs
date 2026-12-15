//! Keep the directory entry used for unlink separate from the object used for file I/O.
use super::paths::utf8_path;
use super::*;

#[derive(Clone, Debug)]
pub(crate) struct PatchOperand {
    pub entry: ResolvedPath,
    pub target: TargetPlan,
}

impl PatchOperand {
    pub fn resolved(&self) -> &ResolvedPath {
        target_resolved(&self.target)
    }

    // A move writes the destination before unlinking the source entry.
    // Two distinct names may still refer to the same file.
    pub fn check_move_to(&self, destination: &Self) -> Result<(), WorkspaceFsError> {
        if self.entry == destination.entry {
            return Err(WorkspaceFsError::InvalidRequest(format!(
                "cannot move {} to itself",
                self.entry.native_text()
            )));
        }
        Ok(())
    }

    pub fn policy_paths(&self) -> impl Iterator<Item = &ResolvedPath> {
        std::iter::once(&self.entry)
            .chain((self.resolved() != &self.entry).then_some(self.resolved()))
    }
}

pub(crate) fn patch_operand(
    policy: &WorkspaceFsPolicy,
    path: &Path,
    follow_links: bool,
) -> Result<PatchOperand, WorkspaceFsError> {
    let absolute = policy.requested_path(&utf8_path(path)?)?;
    if !follow_links {
        for component in absolute.ancestors() {
            if fs::symlink_metadata(component).is_ok_and(|m| m.file_type().is_symlink()) {
                return Err(WorkspaceFsError::InvalidRequest(format!(
                    "patch cannot follow link {}",
                    component.display()
                )));
            }
        }
    }
    let parent = absolute
        .parent()
        .ok_or_else(|| WorkspaceFsError::InvalidRequest("patch path needs a parent".into()))?;
    let parent = resolve_patch_target(policy, parent)?;
    let name = absolute
        .file_name()
        .ok_or_else(|| WorkspaceFsError::InvalidRequest("patch path needs a file name".into()))?;
    let entry =
        ResolvedPath::resolve_child(target_resolved(&parent), name).map_err(resolution_error)?;
    policy.ensure_unprotected(&entry)?;
    let mut path = entry.native().to_owned();
    let mut seen = HashSet::new();
    let target = loop {
        if fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_symlink()) {
            if !seen.insert(PathKey::of(&path)) {
                return Err(WorkspaceFsError::Resolution("symbolic link cycle".into()));
            }
            let link = fs::read_link(&path).map_err(|e| WorkspaceFsError::Io(e.to_string()))?;
            path = path.parent().unwrap_or(entry.native()).join(link);
        } else {
            break resolve_patch_target(policy, &path)?;
        }
    };
    Ok(PatchOperand { entry, target })
}

/// Keep an obstructing file in the approval identity. An earlier hunk may remove it
/// before this Add or Move creates the parent directory.
fn resolve_patch_target(
    policy: &WorkspaceFsPolicy,
    path: &Path,
) -> Result<TargetPlan, WorkspaceFsError> {
    let error = match resolve_target(policy, &utf8_path(path)?, true) {
        Ok(target) => return Ok(target),
        Err(error) => error,
    };
    for ancestor in path.ancestors().skip(1) {
        if fs::symlink_metadata(ancestor).is_err() {
            continue;
        }
        let parent = resolve_existing(policy, &utf8_path(ancestor)?, None)?;
        if parent.identity.kind != WorkspacePathKind::File {
            return Err(error);
        }
        let mut target = parent.resolved.clone();
        for name in path
            .strip_prefix(ancestor)
            .map_err(|_| WorkspaceFsError::PathChanged)?
            .components()
        {
            target =
                ResolvedPath::resolve_child(&target, name.as_os_str()).map_err(resolution_error)?;
        }
        policy.ensure_unprotected(&target)?;
        return Ok(TargetPlan::Missing(MissingPathPlan { target, parent }));
    }
    Err(error)
}
