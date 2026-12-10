// Derived from OpenAI Codex (https://github.com/openai/codex),
// `codex-rs/git-utils/src/info.rs` (`local_git_branches`,
// `current_branch_name`, `recent_commits`) and `src/branch.rs`
// (`merge_base_with_head`) at commit `57a808a392`.
// The unified diff follows `codex-rs/tui/src/get_git_diff.rs` at `rust-v0.93.0`.
// Copyright 2025 OpenAI. Licensed under the Apache License, Version 2.0
// (http://www.apache.org/licenses/LICENSE-2.0).
// Modified for hanafubuki-agent: `git` runs through the Agent's
// `ExecutorManager`; a failure is an error rather than an empty answer,
// except a repository without commits, which has none; a commit carries no
// timestamp; the merge base is taken with the local branch, never its
// upstream when the upstream is ahead.

//! What to review: a repository's local branches, its current branch, its
//! latest commits and the merge base of `HEAD` with a branch.

use std::path::Path;

use hanafubuki_agent_process::executor::ExecutorManager;

use crate::git::{git, git_output, git_text, git_text_unless_one};
use crate::WorktreeError;

/// A commit of the current branch's history.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitCommit {
    pub sha: String,
    /// The first line of its message.
    pub subject: String,
}

/// Read-only questions about the repository a directory is in, every
/// `git` run through `executor`.
#[derive(Clone)]
pub struct GitQueries {
    executor: ExecutorManager,
}

impl GitQueries {
    pub fn new(executor: ExecutorManager) -> Self {
        Self { executor }
    }

    /// Staged and unstaged patches, followed by untracked file names.
    /// Every query uses the same owned executor as the worktree operations.
    pub fn working_tree_diff(&self, cwd: &Path) -> Result<String, WorktreeError> {
        let staged = git_text(
            &self.executor,
            cwd,
            &["diff", "--no-ext-diff", "--no-textconv", "--cached"],
        )?;
        let unstaged = git_text(
            &self.executor,
            cwd,
            &["diff", "--no-ext-diff", "--no-textconv"],
        )?;
        let untracked = git_text(
            &self.executor,
            cwd,
            &["ls-files", "--others", "--exclude-standard"],
        )?;
        let mut sections = Vec::new();
        if !staged.is_empty() {
            sections.push(format!("Staged changes\n{staged}"));
        }
        if !unstaged.is_empty() {
            sections.push(format!("Unstaged changes\n{unstaged}"));
        }
        if !untracked.is_empty() {
            sections.push(format!("Untracked files\n{untracked}"));
        }
        Ok(sections.join("\n\n"))
    }

    /// Unified patches under this workspace, including the content of untracked files.
    /// A directory outside a work tree has no diff view.
    pub fn display_diff(&self, cwd: &Path) -> Result<Option<String>, WorktreeError> {
        let (status, inside, _) =
            git_output(&self.executor, cwd, &["rev-parse", "--is-inside-work-tree"])?;
        if status != Some(0) || inside.trim_ascii() != b"true" {
            return Ok(None);
        }
        let mut patch = git(
            &self.executor,
            cwd,
            &[
                "diff",
                "--relative",
                "--no-ext-diff",
                "--no-textconv",
                "--",
                ".",
            ],
        )?;
        let untracked = git(
            &self.executor,
            cwd,
            &[
                "ls-files",
                "-z",
                "--others",
                "--exclude-standard",
                "--",
                ".",
            ],
        )?;
        let null = if cfg!(windows) { "NUL" } else { "/dev/null" };
        for path in untracked.split(|b| *b == 0).filter(|name| !name.is_empty()) {
            let path = std::str::from_utf8(path).map_err(|e| WorktreeError::Git(e.to_string()))?;
            let (status, stdout, stderr) = git_output(
                &self.executor,
                cwd,
                &[
                    "diff",
                    "--no-index",
                    "--no-ext-diff",
                    "--no-textconv",
                    "--",
                    null,
                    path,
                ],
            )?;
            if !matches!(status, Some(0 | 1)) {
                return Err(WorktreeError::Git(
                    String::from_utf8_lossy(&stderr).into_owned(),
                ));
            }
            patch.extend(stdout);
        }
        Ok(Some(String::from_utf8_lossy(&patch).into_owned()))
    }

    /// Limits review evidence to the selected workspace, including when it is a repository subdirectory.
    pub fn workspace_changes(
        &self,
        cwd: &Path,
        patch: bool,
        excluded: &[String],
    ) -> Result<String, WorktreeError> {
        let exclusions = excluded
            .iter()
            .map(|p| format!(":(exclude,literal){p}"))
            .collect::<Vec<_>>();
        let query = |flags: Vec<&str>| {
            let mut args: Vec<&_> = flags.iter().copied().chain(["--", "."]).collect();
            args.extend(exclusions.iter().map(String::as_str));
            git_text(&self.executor, cwd, &args)
        };
        let mut text = query(vec!["status", "--porcelain", "--untracked-files=all"])?;
        if patch {
            for staged in [false, true] {
                let mut args = vec!["diff", "--relative", "--no-ext-diff", "--no-textconv"];
                if staged {
                    args.push("--cached");
                }
                text.push('\n');
                text.push_str(&query(args)?);
            }
        }
        Ok(text)
    }

    /// Tests one literal path, including spaces and Git pathspec metacharacters.
    pub fn listed_file(
        &self,
        cwd: &Path,
        path: &str,
        tracked: bool,
    ) -> Result<bool, WorktreeError> {
        let mut args = vec!["--literal-pathspecs", "ls-files", "-z"];
        if !tracked {
            args.extend(["--others", "--exclude-standard"]);
        }
        args.extend(["--", path]);
        let result = git(&self.executor, cwd, &args)?;
        Ok(result.strip_suffix(&[0]) == Some(path.as_bytes()))
    }

    /// The local branches by name, the default one (`main`, else `master`)
    /// first.
    pub fn local_branches(&self, cwd: &Path) -> Result<Vec<String>, WorktreeError> {
        let listing = git_text(
            &self.executor,
            cwd,
            &["for-each-ref", "--format=%(refname:short)", "refs/heads"],
        )?;
        let mut branches = listing
            .lines()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_string)
            .collect::<Vec<_>>();
        branches.sort_unstable();
        if let Some(position) = ["main", "master"]
            .iter()
            .find_map(|default| branches.iter().position(|name| name == default))
        {
            let default = branches.remove(position);
            branches.insert(0, default);
        }
        Ok(branches)
    }

    /// The branch checked out; `None` while `HEAD` is detached.
    pub fn current_branch(&self, cwd: &Path) -> Result<Option<String>, WorktreeError> {
        let branch = git_text(&self.executor, cwd, &["branch", "--show-current"])?;
        Ok(Some(branch.trim().to_string()).filter(|branch| !branch.is_empty()))
    }

    /// The latest `limit` commits of `HEAD`'s history, newest first.
    pub fn recent_commits(
        &self,
        cwd: &Path,
        limit: usize,
    ) -> Result<Vec<GitCommit>, WorktreeError> {
        if git_text_unless_one(
            &self.executor,
            cwd,
            &["rev-parse", "--verify", "--quiet", "HEAD^{commit}"],
        )?
        .is_none()
        {
            return Ok(Vec::new());
        }
        let limit = limit.to_string();
        let log = git(
            &self.executor,
            cwd,
            &[
                "log",
                "-n",
                &limit,
                "--pretty=format:%H%x1f%s",
                "--end-of-options",
                "HEAD",
            ],
        )?;
        Ok(String::from_utf8_lossy(&log)
            .lines()
            .filter_map(|line| {
                let (sha, subject) = line.split_once('\u{1f}')?;
                Some(GitCommit {
                    sha: sha.trim().to_string(),
                    subject: subject.trim().to_string(),
                })
            })
            .filter(|commit| !commit.sha.is_empty())
            .collect())
    }

    /// The merge base of `HEAD` and the local `branch`; `None` when either
    /// does not name a commit or they share no history.
    pub fn merge_base_with_head(
        &self,
        cwd: &Path,
        branch: &str,
    ) -> Result<Option<String>, WorktreeError> {
        for revision in ["HEAD^{commit}".to_string(), format!("{branch}^{{commit}}")] {
            if git_text_unless_one(
                &self.executor,
                cwd,
                &[
                    "rev-parse",
                    "--verify",
                    "--quiet",
                    "--end-of-options",
                    &revision,
                ],
            )?
            .is_none()
            {
                return Ok(None);
            }
        }
        git_text_unless_one(
            &self.executor,
            cwd,
            &["merge-base", "--end-of-options", "HEAD", branch],
        )
    }
}
