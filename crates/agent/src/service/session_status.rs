use crate::{
    AdvisorSessionStatus, AgentApplicationService, AgentBackgroundStatus, AgentError,
    AgentSessionId, AgentSessionRuntimeSnapshot,
};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentSessionStatusView {
    pub session: AgentSessionRuntimeSnapshot,
    pub advisor: Option<AdvisorSessionStatus>,
    pub background: Option<AgentBackgroundStatus>,
    pub tree_background: Option<AgentBackgroundStatus>,
    pub git_branch: Option<String>,
    pub images_refused: Option<String>,
}

impl AgentApplicationService {
    pub fn session_status_view(
        &self,
        id: AgentSessionId,
    ) -> Result<AgentSessionStatusView, AgentError> {
        let session = self.snapshot(id)?;
        let background = self.background_status(id).ok();
        let tree_background = match session.parent_session_id {
            None => background,
            Some(parent) => crate::wake::root_of(&self.driver, parent)
                .ok()
                .and_then(|root| self.background_status(root).ok()),
        };
        let images_refused = (!session.input_capabilities.image_input).then(|| {
            self.session_model_metadata(id)
                .ok()
                .and_then(|meta| meta.image_input)
                .filter(|known| !known.value)
                .map(|known| known.source.label().to_string())
                .unwrap_or_else(|| "turned off in the settings".to_string())
        });
        Ok(AgentSessionStatusView {
            session,
            advisor: self.advisor_session_status(id),
            background,
            tree_background,
            git_branch: self
                .session_workspace_roots(id)
                .ok()
                .and_then(|roots| git_branch(roots.primary())),
            images_refused,
        })
    }
}
/// The branch checked out in the Git repository `directory` is in (a short
/// commit when detached), read from its `HEAD` file: no process is started.
fn git_branch(directory: &Path) -> Option<String> {
    let git_dir = directory.ancestors().find_map(git_dir)?;
    let head = std::fs::read_to_string(git_dir.join("HEAD")).ok()?;
    let head = head.trim();
    match head.strip_prefix("ref: ") {
        Some(reference) => Some(
            reference
                .strip_prefix("refs/heads/")
                .unwrap_or(reference)
                .to_string(),
        ),
        None => Some(head.chars().take(7).collect()).filter(|short: &String| !short.is_empty()),
    }
}

/// The Git directory of a repository rooted at `directory`: `.git`, or the
/// one a `.git` file names (a worktree's, a submodule's).
fn git_dir(directory: &Path) -> Option<PathBuf> {
    let dot_git = directory.join(".git");
    if dot_git.is_dir() {
        return Some(dot_git);
    }
    let pointer = std::fs::read_to_string(&dot_git).ok()?;
    let target = pointer.trim().strip_prefix("gitdir:")?.trim();
    Some(directory.join(target))
}

#[cfg(test)]
mod tests;
