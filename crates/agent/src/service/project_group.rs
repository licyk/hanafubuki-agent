// Modified from OpenAI Codex 57a808a392 (Apache-2.0).
use crate::{normalize_path, relative_below, AgentSessionPage, PathKey};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
};

pub use hanafubuki_agent_client_types::AgentProjectGroup;

pub fn session_project_group(cwd: &str) -> AgentProjectGroup {
    let location = |path: &Path| {
        let name = std::env::home_dir()
            .and_then(|home| relative_below(path, &home))
            .map(|rest| Path::new("~").join(rest))
            .unwrap_or_else(|| path.to_path_buf());
        (PathKey::of(path).digest_bytes(), name.display().to_string())
    };
    let directory = Path::new(cwd);
    AgentProjectGroup {
        directory: location(directory),
        project: location(&project(directory)),
    }
}

pub use hanafubuki_agent_client_types::AgentProjectPage;
pub fn group_project_sessions(page: AgentSessionPage) -> AgentProjectPage {
    let mut places = HashMap::new();
    for cwd in page.sessions.iter().filter_map(|row| row.cwd.as_ref()) {
        places
            .entry(cwd.clone())
            .or_insert_with(|| session_project_group(cwd));
    }
    AgentProjectPage { page, places }
}

/// The project `cwd` is in: within a worktree's checkout, the same
/// directory within the repository's main checkout; else `cwd` itself.
fn project(cwd: &Path) -> PathBuf {
    for root in cwd.ancestors() {
        let dot_git = root.join(".git");
        if dot_git.is_dir() {
            break;
        }
        if dot_git.is_file() {
            let main = main_checkout(root, &dot_git)
                .and_then(|main| Some(main.join(relative_below(cwd, root)?)));
            return main.unwrap_or_else(|| cwd.to_path_buf());
        }
    }
    cwd.to_path_buf()
}

/// The main checkout of the worktree rooted at `root`: its `.git` file
/// names the worktree's Git directory, whose `commondir` names the main
/// checkout's `.git`. A submodule's Git directory has no `commondir`.
fn main_checkout(root: &Path, dot_git: &Path) -> Option<PathBuf> {
    let pointer = fs::read_to_string(dot_git).ok()?;
    let git_dir = root.join(pointer.trim().strip_prefix("gitdir:")?.trim());
    let common = fs::read_to_string(git_dir.join("commondir")).ok()?;
    let common = normalize_path(git_dir.join(common.trim())).ok()?;
    if common.file_name()? != ".git" {
        return None;
    }
    common.parent().map(Path::to_path_buf)
}
