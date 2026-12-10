use std::fs::{self, File};
use std::io::{BufReader, Read};
use std::sync::Arc;

use hanafubuki_agent_approval::{ApprovalActionKind, AuthorizedAction};
use hanafubuki_agent_foundation::cancellation::CancellationToken;
use parking_lot::RwLock;

use crate::atomic_write::{
    atomic_write, AtomicPublishHook, AtomicPublishMode, NoopAtomicPublishHook,
};
use hanafubuki_agent_foundation::paths::ResolvedPath;

use crate::model::*;
use crate::policy::WorkspaceFsPolicy;
use crate::resolver::{
    identity_from_metadata, prepare_operation, sha256_hex, target_resolved, ExistingPathPlan,
    MissingPathPlan, PatchFilePlan, TargetPlan, WorkspaceOperationPlan,
};
use crate::PreparedWorkspaceOperation;

const IO_CHUNK_BYTES: usize = 64 * 1024;
const MAX_PREVIEW_BYTES: usize = 512;

#[derive(Clone)]
struct PatchWriteScope {
    writable: Vec<ResolvedPath>,
    excluded: Vec<ResolvedPath>,
}

#[derive(Clone)]
pub struct WorkspaceFsService {
    /// Shared by every clone, so a replaced policy applies to all of them.
    policy: Arc<RwLock<Arc<WorkspaceFsPolicy>>>,
    publish_hook: Arc<dyn AtomicPublishHook>,
    follow_patch_links: bool,
    patch_environments: Arc<std::collections::BTreeMap<String, WorkspaceFsPolicy>>,
    patch_writable_roots: Option<PatchWriteScope>,
}

impl WorkspaceFsService {
    pub fn new(policy: WorkspaceFsPolicy) -> Self {
        Self {
            policy: Arc::new(RwLock::new(Arc::new(policy))),
            publish_hook: Arc::new(NoopAtomicPublishHook),
            follow_patch_links: true,
            patch_environments: Default::default(),
            patch_writable_roots: None,
        }
    }

    /// Replaces the policy of this service and every clone of it: when the
    /// workspace roots change. An operation already prepared keeps the
    /// policy it was prepared under.
    pub fn replace_policy(&self, policy: WorkspaceFsPolicy) {
        *self.policy.write() = Arc::new(policy);
    }

    /// Returns an independent policy view, preserving the publish adapter.
    pub fn with_workspace_roots(
        &self,
        roots: Vec<std::path::PathBuf>,
    ) -> Result<Self, WorkspaceFsError> {
        let policy = self.policy();
        let policy = WorkspaceFsPolicy::new(
            roots,
            policy
                .protected_roots()
                .iter()
                .map(|root| root.native().to_path_buf()),
        )?;
        Ok(Self {
            policy: Arc::new(RwLock::new(Arc::new(policy))),
            publish_hook: self.publish_hook.clone(),
            ..self.clone()
        })
    }

    /// Protected subtrees to omit when a repository query reads the workspace outside this service.
    pub fn repository_exclusions(
        &self,
        root: &hanafubuki_agent_foundation::paths::ResolvedPath,
    ) -> Result<Vec<String>, WorkspaceFsError> {
        let policy = self.policy();
        policy.ensure_unprotected(root)?;
        let depth = root.native().components().count();
        Ok(policy
            .protected_roots()
            .iter()
            .filter(|p| p.starts_with(root))
            .map(|p| {
                p.native()
                    .components()
                    .skip(depth)
                    .map(|c| c.as_os_str().to_string_lossy())
                    .collect::<Vec<_>>()
                    .join("/")
            })
            .collect())
    }

    /// Select whether execution may traverse links under the admitted sandbox policy.
    pub fn with_patch_link_following(mut self, follow: bool) -> Self {
        self.follow_patch_links = follow;
        self
    }

    fn policy(&self) -> Arc<WorkspaceFsPolicy> {
        self.policy.read().clone()
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn with_publish_hook(
        policy: WorkspaceFsPolicy,
        publish_hook: Arc<dyn AtomicPublishHook>,
    ) -> Self {
        Self {
            policy: Arc::new(RwLock::new(Arc::new(policy))),
            publish_hook,
            follow_patch_links: true,
            patch_environments: Default::default(),
            patch_writable_roots: None,
        }
    }

    pub fn prepare(
        &self,
        request: &WorkspaceFsRequest,
    ) -> Result<PreparedWorkspaceOperation, WorkspaceFsError> {
        self.bound_request(request)?.prepare_bound(request)
    }

    fn prepare_bound(
        &self,
        request: &WorkspaceFsRequest,
    ) -> Result<PreparedWorkspaceOperation, WorkspaceFsError> {
        let mut prepared = prepare_operation(&self.policy(), request)?;
        if let Some(roots) = &self.patch_writable_roots {
            prepared.classify_patch_sandbox(&roots.writable, &roots.excluded);
        }
        Ok(prepared)
    }

    pub fn execute(
        &self,
        request: &WorkspaceFsRequest,
        approval: Option<&AuthorizedAction>,
        cancellation: &CancellationToken,
    ) -> Result<WorkspaceFsResult, WorkspaceFsError> {
        let bound = self.bound_request(request)?;
        let prepared = bound.prepare_bound(request)?;
        if prepared.action().kind != ApprovalActionKind::FileRead {
            let approved = approval.ok_or(WorkspaceFsError::ApprovalRequired)?;
            if approved.action() != prepared.action() {
                return Err(WorkspaceFsError::ApprovalMismatch);
            }
        } else if approval.is_some() {
            return Err(WorkspaceFsError::ApprovalMismatch);
        }
        if cancellation.is_cancelled() {
            return Err(WorkspaceFsError::Cancelled);
        }
        let escalated = prepared.action().sandbox_escalation.is_some();
        match prepared.plan {
            WorkspaceOperationPlan::ListDirectory {
                root,
                max_depth,
                max_entries,
            } => self.list_directory(root, max_depth, max_entries, cancellation),
            WorkspaceOperationPlan::SearchText {
                root,
                matcher,
                max_depth,
                max_results,
                max_bytes,
            } => self.search_text(
                root,
                &matcher,
                max_depth,
                max_results,
                max_bytes,
                cancellation,
            ),
            WorkspaceOperationPlan::ReadFile {
                file,
                start,
                end_line,
                max_bytes,
                line_numbers,
            } => self.read_file(file, start, end_line, max_bytes, line_numbers, cancellation),
            WorkspaceOperationPlan::WriteFile {
                target,
                content,
                content_sha256,
                overwrite,
            } => self.write_file(
                target,
                content,
                content_sha256,
                overwrite,
                false,
                cancellation,
            ),
            WorkspaceOperationPlan::ApplyPatch { changes } => {
                let follow = bound.follow_patch_links && !escalated;
                bound
                    .with_patch_link_following(follow)
                    .apply_patch(changes, cancellation)
            }
            WorkspaceOperationPlan::MovePath {
                source,
                destination,
            } => self.move_path(source, destination, cancellation),
            WorkspaceOperationPlan::DeletePath { target, recursive } => {
                self.delete_path(target, recursive, cancellation)
            }
        }
    }
}

mod binary;
mod listing;
mod mutations;
mod patch_context;
mod patch_execute;
mod platform_move;
mod read;
mod revalidate;
mod search;
mod write;

use binary::bounded_utf8;
use platform_move::move_no_replace;
use revalidate::*;
