//! The worktree calls: Git worktrees of the repository the Agent works in,
//! served by the `worktree` plugin row (`hanafubuki-agent-plugin-worktree`)
//! through the feature helper. A standalone consumer moves into one with
//! `AgentRuntime::set_working_directory`.

use std::path::PathBuf;
use std::sync::Arc;

use hanafubuki_agent_kernel::{AgentError, AgentSessionId};
use hanafubuki_agent_plugin_worktree::{WorktreeService, WORKTREE_PLUGIN};
use hanafubuki_agent_worktree::Worktree;
use serde::{Deserialize, Serialize};

use super::AgentApplicationService;

/// A worktree under the data directory's `worktrees/`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentWorktree {
    /// Its root.
    pub path: PathBuf,
    /// The commit checked out.
    pub head: String,
    /// The branch checked out; `None` while detached, as a new worktree is.
    pub branch: Option<String>,
    /// The session it belongs to.
    pub owner: Option<AgentSessionId>,
}

impl AgentApplicationService {
    /// A new worktree of the repository the working directory (the first
    /// workspace root) is in, detached at its `HEAD`, and bound to `owner`
    /// when there is one; a worktree that could not be bound is removed.
    pub async fn worktree_create(
        &self,
        owner: Option<AgentSessionId>,
    ) -> Result<AgentWorktree, AgentError> {
        self.worktree_create_from(owner, owner).await
    }

    pub async fn worktree_create_from(
        &self,
        session: Option<AgentSessionId>,
        owner: Option<AgentSessionId>,
    ) -> Result<AgentWorktree, AgentError> {
        let source = self.workspace_directory(session).await?;
        self.feature(
            WORKTREE_PLUGIN,
            |worktrees: Arc<WorktreeService>| async move {
                let created = worktrees
                    .create(source.clone())
                    .await
                    .map_err(worktree_error)?;
                if let Some(owner) = owner {
                    let path = created.path.clone();
                    if let Err(error) = worktrees.bind(path.clone(), owner.to_string()).await {
                        let removed = worktrees.remove(source, path.clone()).await;
                        return Err(worktree_error(match removed {
                            Ok(()) => error,
                            Err(removal) => format!(
                                "{error}; the worktree {} was not removed: {removal}",
                                path.display()
                            ),
                        }));
                    }
                }
                Ok(AgentWorktree {
                    owner,
                    ..agent_worktree(created)
                })
            },
        )
        .await
    }

    pub(super) async fn workspace_directory(
        &self,
        session: Option<AgentSessionId>,
    ) -> Result<PathBuf, AgentError> {
        Ok(match session {
            Some(id) => self
                .driver
                .workspace_roots_async(id)
                .await?
                .primary()
                .clone(),
            None => self.working_directory().await?,
        })
    }

    pub async fn worktree_unavailability(
        &self,
        session: Option<AgentSessionId>,
    ) -> Result<Option<String>, AgentError> {
        let cwd = self.workspace_directory(session).await?;
        if !cwd.ancestors().any(|dir| dir.join(".git").exists()) {
            return Ok(Some(format!("{} is not in a Git repository; a worktree is made from the repository the working directory is in",cwd.display())));
        }
        let status = self
            .plugin_status()
            .into_iter()
            .find(|row| row.name == WORKTREE_PLUGIN);
        Ok(match status {
            Some(row) if row.state == crate::AgentPluginState::Active => None,
            Some(row) => {
                let state = format!("{:?}", row.state).to_lowercase();
                let error = row.error.map(|why| format!(": {why}")).unwrap_or_default();
                Some(format!(
                    "worktrees are unavailable: the worktree plugin is {state}{error}"
                ))
            }
            None => Some("worktrees are unavailable: there is no worktree plugin".into()),
        })
    }

    /// The worktrees of the repository the working directory is in.
    pub async fn worktree_list(&self) -> Result<Vec<AgentWorktree>, AgentError> {
        self.worktree_list_in(self.working_directory().await?).await
    }

    pub async fn worktree_list_for_session(
        &self,
        session_id: AgentSessionId,
    ) -> Result<Vec<AgentWorktree>, AgentError> {
        self.worktree_list_in(
            self.driver
                .workspace_roots_async(session_id)
                .await?
                .primary()
                .clone(),
        )
        .await
    }

    async fn worktree_list_in(&self, source: PathBuf) -> Result<Vec<AgentWorktree>, AgentError> {
        self.feature(
            WORKTREE_PLUGIN,
            |worktrees: Arc<WorktreeService>| async move {
                let listed = worktrees.list(source).await.map_err(worktree_error)?;
                Ok(listed.into_iter().map(agent_worktree).collect())
            },
        )
        .await
    }

    /// Binds the worktree at `path` to `owner`; one another session owns is
    /// refused.
    pub async fn worktree_bind(
        &self,
        path: PathBuf,
        owner: AgentSessionId,
    ) -> Result<(), AgentError> {
        self.feature(
            WORKTREE_PLUGIN,
            |worktrees: Arc<WorktreeService>| async move {
                worktrees
                    .bind(path, owner.to_string())
                    .await
                    .map_err(worktree_error)
            },
        )
        .await
    }

    /// Removes the worktree at `path`, local changes and all; refused while
    /// the working directory is inside it.
    pub async fn worktree_remove(&self, path: PathBuf) -> Result<(), AgentError> {
        self.worktree_remove_in(self.working_directory().await?, path)
            .await
    }

    pub async fn worktree_remove_for_session(
        &self,
        session_id: AgentSessionId,
        path: PathBuf,
    ) -> Result<(), AgentError> {
        self.worktree_remove_in(
            self.driver
                .workspace_roots_async(session_id)
                .await?
                .primary()
                .clone(),
            path,
        )
        .await
    }

    async fn worktree_remove_in(&self, source: PathBuf, path: PathBuf) -> Result<(), AgentError> {
        self.feature(
            WORKTREE_PLUGIN,
            |worktrees: Arc<WorktreeService>| async move {
                worktrees.remove(source, path).await.map_err(worktree_error)
            },
        )
        .await
    }

    /// The first workspace root, read on the blocking pool as the port
    /// requires.
    pub(super) async fn working_directory(&self) -> Result<PathBuf, AgentError> {
        let workspace = self.workspace.clone();
        hanafubuki_agent_foundation::blocking::run_blocking_operation(
            self.blocking.as_ref(),
            "agent workspace roots",
            move || workspace.roots(),
        )
        .await
        .and_then(|roots| roots)
        .map(|roots| roots.primary().clone())
        .map_err(AgentError::InvalidInput)
    }
}

fn agent_worktree(worktree: Worktree) -> AgentWorktree {
    AgentWorktree {
        path: worktree.path,
        head: worktree.head,
        branch: worktree.branch,
        // An owner that is not a session number names no session.
        owner: worktree
            .owner
            .and_then(|owner| owner.parse().ok())
            .map(AgentSessionId::new),
    }
}

fn worktree_error(message: String) -> AgentError {
    AgentError::InvalidInput(message)
}
