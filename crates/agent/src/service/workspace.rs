//! Moving a running Agent's tools to new workspace roots: what
//! `AgentRuntime::set_working_directory` asks of the running instance. The
//! sessions stay live; each learns the new roots from the `workspace_roots`
//! section of its next turn.

use hanafubuki_agent_workspace_fs::WorkspaceFsPolicy;

use super::background_terminals::background_terminal_scope;
use super::AgentApplicationService;
use crate::AgentWorkspaceRoots;

impl AgentApplicationService {
    /// Points the filesystem tools' policy, the commands' working directory
    /// and their workspace-write sandbox at `roots`. Refused, with nothing changed, while a turn, a
    /// compaction or a background terminal runs in any session: each was
    /// started, and approved, in the old workspace.
    pub(crate) fn move_workspace(&self, roots: &AgentWorkspaceRoots) -> Result<(), String> {
        if let Some(busy) = self.workspace_in_use() {
            return Err(format!("the working directory cannot change while {busy}"));
        }
        let policy =
            WorkspaceFsPolicy::new(roots.roots().to_vec(), self.workspace.protected_roots())
                .map_err(|error| error.to_string())?;
        self.files.replace_policy(policy);
        self.executions.set_workspace_roots(roots.roots().to_vec());
        log::info!(
            "agent workspace moved count={} primary={}",
            roots.roots().len(),
            roots.primary().display()
        );
        Ok(())
    }

    /// What runs in the current workspace, if anything: the first turn,
    /// compaction or background terminals found.
    fn workspace_in_use(&self) -> Option<String> {
        for session in self.core.list_snapshots() {
            let id = session.id;
            if session.turn.is_some_and(|turn| !turn.phase.is_terminal()) {
                return Some(format!("a turn runs in session {id}"));
            }
            if session
                .compaction
                .is_some_and(|compaction| !compaction.status.is_terminal())
            {
                return Some(format!("a compaction runs in session {id}"));
            }
            let running = background_terminal_scope(id)
                .ok()
                .and_then(|scope| self.executions.list_background_terminals(&scope).ok())
                .map_or(0, |terminals| {
                    terminals
                        .iter()
                        .filter(|terminal| !terminal.status.is_terminal())
                        .count()
                });
            if running > 0 {
                return Some(format!(
                    "{running} background terminal(s) run in session {id}"
                ));
            }
        }
        None
    }
}

/// Host request to change one conversation's authoritative directory.
#[derive(Clone, Debug)]
pub struct AgentSessionWorkspaceRequest {
    pub session_id: hanafubuki_agent_kernel::AgentSessionId,
    pub generation: hanafubuki_agent_kernel::AgentGeneration,
    pub revision: hanafubuki_agent_kernel::AgentRevision,
    pub paths: Vec<String>,
}

impl AgentApplicationService {
    pub async fn create_session_with_workspace(
        &self,
        mode: hanafubuki_agent_kernel::AgentSessionMode,
        role: Option<String>,
        path: String,
    ) -> Result<hanafubuki_agent_kernel::AgentSessionRuntimeSnapshot, String> {
        self.create_session_with_workspaces(mode, role, vec![path])
            .await
    }

    pub async fn create_session_with_workspaces(
        &self,
        mode: hanafubuki_agent_kernel::AgentSessionMode,
        role: Option<String>,
        paths: Vec<String>,
    ) -> Result<hanafubuki_agent_kernel::AgentSessionRuntimeSnapshot, String> {
        self.create_session_with_options(mode, role, None, Some(paths), None)
            .await
    }

    pub fn set_session_workspace(
        &self,
        request: AgentSessionWorkspaceRequest,
    ) -> Result<hanafubuki_agent_kernel::AgentSessionRuntimeSnapshot, String> {
        self.activate_session(request.session_id)
            .map_err(|error| error.to_string())?;
        let workspace = self.resolve_session_workspace(Some(request.session_id), request.paths)?;
        let scope =
            background_terminal_scope(request.session_id).map_err(|error| error.to_string())?;
        if self
            .executions
            .list_background_terminals(&scope)
            .map_err(|error| error.to_string())?
            .iter()
            .any(|terminal| !terminal.status.is_terminal())
        {
            return Err(
                "the session workspace cannot change while its background terminals run"
                    .to_string(),
            );
        }
        self.core
            .set_session_workspace(
                request.session_id,
                request.generation,
                request.revision,
                workspace,
            )
            .map_err(|error| error.to_string())
    }

    pub fn session_workspace_roots(
        &self,
        session_id: hanafubuki_agent_kernel::AgentSessionId,
    ) -> Result<AgentWorkspaceRoots, String> {
        self.activate_session(session_id)
            .map_err(|error| error.to_string())?;
        self.driver
            .workspace_roots(session_id)
            .map_err(|error| error.to_string())
    }

    pub(crate) async fn session_files(
        &self,
        session_id: hanafubuki_agent_kernel::AgentSessionId,
    ) -> Result<hanafubuki_agent_workspace_fs::WorkspaceFsService, String> {
        let service = self.clone();
        hanafubuki_agent_foundation::blocking::run_blocking_operation(
            self.blocking.as_ref(),
            "agent session file policy",
            move || {
                service
                    .files
                    .with_workspace_roots(service.session_workspace_roots(session_id)?.into_vec())
                    .map_err(|error| error.to_string())
            },
        )
        .await?
    }
}

impl AgentApplicationService {
    pub fn set_session_instructions_file(
        &self,
        session: hanafubuki_agent_kernel::AgentSessionId,
        generation: hanafubuki_agent_kernel::AgentGeneration,
        revision: hanafubuki_agent_kernel::AgentRevision,
        file: &str,
    ) -> Result<hanafubuki_agent_kernel::AgentSessionRuntimeSnapshot, String> {
        let workspace = self
            .core
            .session_workspace(session)
            .map_err(|e| e.to_string())?;
        let instructions = self.workspace_instructions(Some(&workspace), file)?;
        self.core
            .set_session_instructions(session, generation, revision, instructions)
            .map_err(|e| e.to_string())
    }

    pub(super) fn workspace_instructions(
        &self,
        workspace: Option<&hanafubuki_agent_kernel::AgentSessionWorkspace>,
        file: &str,
    ) -> Result<String, String> {
        let roots = match workspace.and_then(|w| {
            w.execution_root
                .as_ref()
                .map(|root| (root, &w.additional_roots))
        }) {
            Some((root, additional)) => std::iter::once(root)
                .chain(additional)
                .map(std::path::PathBuf::from)
                .collect(),
            None => self.workspace.roots()?.into_vec(),
        };
        let policy = WorkspaceFsPolicy::new(roots, self.workspace.protected_roots())
            .map_err(|e| e.to_string())?;
        let path = policy
            .resolve_browser_path(std::path::Path::new(file))
            .map_err(|e| e.to_string())?;
        let text = std::fs::read_to_string(path.system())
            .map_err(|e| format!("read instructions {}: {e}", path.native_text()))?;
        if text.trim().is_empty() {
            return Err(format!("instructions file {} is empty", path.native_text()));
        }
        Ok(crate::agent_base_instructions(
            &crate::AgentHostInstructions {
                configured: Some(text),
                ..Default::default()
            },
        ))
    }

    pub(super) fn resolve_session_workspace(
        &self,
        session: Option<hanafubuki_agent_kernel::AgentSessionId>,
        paths: Vec<String>,
    ) -> Result<hanafubuki_agent_kernel::AgentSessionWorkspace, String> {
        let current = match session {
            Some(id) => self.session_workspace_roots(id)?,
            None => self.workspace_roots()?,
        };
        let roots = AgentWorkspaceRoots::resolve_session(
            paths.into_iter().map(|path| current.primary().join(path)),
        )?;
        WorkspaceFsPolicy::new(roots.roots().to_vec(), self.workspace.protected_roots())
            .map_err(|error| error.to_string())?;
        let mut workspace = crate::session_workspace::session_workspace(roots.primary());
        let mut paths = roots
            .into_vec()
            .into_iter()
            .map(|path| path.to_string_lossy().into_owned());
        workspace.execution_root = paths.next();
        workspace.additional_roots = paths.collect();
        Ok(workspace)
    }
}

pub(super) fn open_workspace(
    workspace: &dyn crate::WorkspaceRootsPort,
    executions: &super::AgentExecutionService,
) -> Result<(std::path::PathBuf, super::WorkspaceFsService), String> {
    let workspace_roots = workspace.roots()?;
    // Taken before the roots are consumed below.
    let primary_root = workspace_roots.primary().clone();
    log::info!(
        "agent workspace roots resolved count={} primary={}",
        workspace_roots.roots().len(),
        workspace_roots.primary().display()
    );
    executions.set_workspace_roots(workspace_roots.roots().to_vec());
    let files = super::WorkspaceFsService::new(
        WorkspaceFsPolicy::new(workspace_roots.into_vec(), workspace.protected_roots())
            .map_err(|error| error.to_string())?,
    );
    let mut environments = std::collections::BTreeMap::new();
    for (id, roots) in workspace.patch_environments() {
        let policy = WorkspaceFsPolicy::new(roots.into_vec(), workspace.protected_roots())
            .map_err(|e| e.to_string())?;
        environments.insert(id, policy);
    }
    let files = files
        .with_patch_environments(environments)
        .map_err(|e| e.to_string())?;
    Ok((primary_root, files))
}
