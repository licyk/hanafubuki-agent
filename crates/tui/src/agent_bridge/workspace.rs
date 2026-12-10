//! `/cd`, `/worktree` and `/fork`'s worktree choice onto the facade: the
//! standalone runtime's `set_working_directory`, and the worktree calls
//! (`worktree_create`, `worktree_list`, `worktree_bind`,
//! `worktree_remove`), which the `worktree` plugin row serves. Moving the
//! working directory blocks, so it runs on a thread of its own.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use hanafubuki_agent::{
    AgentHandle, AgentPluginState, AgentRuntime, AgentSessionId, AgentSessionRuntimeSnapshot,
};

use super::commands::no_session;
use super::events::EventSink;
use super::sessions::fork_at_head;
use super::{AgentBridge, AgentReply, SessionCall, SessionReply, TurnUpdate};
use crate::app_event::AppEvent;

/// The plugin row that serves the worktree calls.
const WORKTREE_ROW: &str = "worktree";

/// A new worktree the working directory moved into.
#[derive(Debug)]
pub(crate) struct EnteredWorktree {
    path: PathBuf,
    roots: Vec<PathBuf>,
    /// The fork of the session that continues there; `None` when the next
    /// session the interface creates starts there.
    fork: Option<AgentSessionId>,
}

impl AgentBridge {
    pub(crate) fn start_diff(&self, sender: crate::app_event::AppEventSender) {
        let backend = self.backend.clone();
        let session = self.session_id;
        self.spawn(move |_| async move {
            let text = match backend.display_diff(session).await {
                Ok(Some(diff)) => diff,
                Ok(None) => "`/diff` — _not inside a git repository_".to_string(),
                Err(error) => format!("Failed to compute diff: {error}"),
            };
            sender.send(AppEvent::DiffResult(text));
            Ok(None)
        });
    }

    /// What the workspace calls answer: the roots, and the directories of
    /// the path `/cd`'s picker asked about.
    pub(super) fn workspace_reply(
        &mut self,
        call: SessionCall,
    ) -> Result<Option<TurnUpdate>, String> {
        match call {
            SessionCall::Roots => Ok(Some(super::sessions::reply(SessionReply::Roots(
                self.workspace_roots(),
            )))),
            SessionCall::ListDirectories(path) => {
                Ok(Some(super::sessions::reply(self.directories(path)?)))
            }
            SessionCall::ChangeDirectory(path) => {
                self.change_directory(path);
                Ok(None)
            }
            // The dispatch below sends only these three here.
            _ => Ok(None),
        }
    }

    /// The directories `/cd`'s picker lists: those of `path`, or of the
    /// directory the session works in when none is given.
    pub(super) fn directories(&self, path: Option<PathBuf>) -> Result<SessionReply, String> {
        let Some(path) = path.or_else(|| self.workspace_cwd().map(PathBuf::from)) else {
            return Ok(SessionReply::Directories {
                path: PathBuf::new(),
                entries: Vec::new(),
                error: Some("there is no working directory to browse from".to_string()),
                label: self.backend.label(),
            });
        };
        let backend = self.backend.clone();
        let asked = path.clone();
        let (entries, error) = match block_on_backend(&self.agent, move || async move {
            backend.list_directories(asked).await
        }) {
            Ok(entries) => (entries, None),
            // An unreadable directory is reported as one, not as an empty
            // one: the picker would otherwise look like a directory with
            // nothing in it.
            Err(error) => (Vec::new(), Some(error)),
        };
        Ok(SessionReply::Directories {
            path,
            entries,
            error,
            label: self.backend.label(),
        })
    }

    /// Applies a `/cd` typed against a peer before its session existed: the
    /// path was remembered, and now there is a session to move.
    pub(super) fn apply_pending_remote_workspace(
        &mut self,
        session_id: AgentSessionId,
    ) -> Result<(), String> {
        let Some(path) = self.pending_remote_workspace.take() else {
            return Ok(());
        };
        let backend = self.backend.clone();
        super::workspace::block_on_backend(&self.agent, move || async move {
            backend
                .set_working_directory(session_id, path)
                .await
                .map(|_| ())
        })
        .map_err(|error| format!("the working directory was not changed: {error}"))
    }

    /// Makes `path` the working directory, off the interface's thread.
    pub(super) fn change_directory(&mut self, path: PathBuf) {
        self.pending_worktree = None;
        if !self.backend.is_remote() {
            let runtime = self.runtime.clone();
            self.blocking_session_call("cd", move |_| {
                runtime
                    .set_working_directory(&path)
                    .map(|roots| SessionReply::DirectoryChanged(roots.into_vec()))
                    .map_err(|error| format!("the working directory was not changed: {error}"))
            });
            return;
        }
        // A peer's workspace is a session's, so a `/cd` with no session yet
        // has nothing to move. It is remembered and applied when the session
        // is created, and the interface shows it at once — `/cd` is an
        // immediate command, and a person who typed it should see the change
        // rather than wait for a session to exist.
        let Some(session_id) = self.session_id else {
            self.pending_remote_workspace = Some(path.clone());
            self.app_event_tx
                .send(AppEvent::AgentReply(AgentReply::Update(Box::new(
                    super::sessions::reply(SessionReply::DirectoryChanged(vec![path])),
                ))));
            return;
        };
        let backend = self.backend.clone();
        let agent = self.agent.clone();
        let app_event_tx = self.app_event_tx.clone();
        std::thread::spawn(move || {
            let done = super::workspace::block_on_backend(&agent, {
                let backend = backend.clone();
                let path = path.clone();
                move || async move { backend.set_working_directory(session_id, path).await }
            })
            .map(SessionReply::DirectoryChanged)
            .unwrap_or_else(|error| SessionReply::Failed {
                command: "cd",
                error: format!("the working directory was not changed: {error}"),
            });
            app_event_tx.send(AppEvent::AgentReply(AgentReply::Update(Box::new(
                super::sessions::reply(done),
            ))));
        });
    }

    /// Why no worktree can be made here, if none can: the working
    /// directory is in no Git repository, or the `worktree` row does not
    /// run.
    pub(crate) fn worktrees_unavailable(&self) -> Option<String> {
        let root = self.workspace_roots().into_iter().next();
        match &root {
            Some(root) if in_git_repository(root) => {}
            Some(root) => {
                return Some(format!(
                    "{} is not in a Git repository; a worktree is made from the repository the \
                     working directory is in",
                    root.display()
                ))
            }
            None => return Some("there is no working directory".to_string()),
        }
        let row = self
            .agent
            .plugin_status()
            .into_iter()
            .find(|status| status.name == WORKTREE_ROW);
        match row {
            Some(row) if row.state == AgentPluginState::Active => None,
            Some(row) => {
                let state = format!("{:?}", row.state).to_lowercase();
                Some(match row.error {
                    Some(error) => {
                        format!(
                            "worktrees are unavailable: the worktree plugin is {state}: {error}"
                        )
                    }
                    None => format!("worktrees are unavailable: the worktree plugin is {state}"),
                })
            }
            None => Some("worktrees are unavailable: there is no worktree plugin".to_string()),
        }
    }

    pub(super) fn worktree_menu(&self) -> Result<TurnUpdate, String> {
        if let Some(reason) = self.worktrees_unavailable() {
            return Err(reason);
        }
        Ok(TurnUpdate::Session(SessionReply::WorktreeMenu {
            conversation: self.session_id.is_some(),
        }))
    }

    /// Makes a worktree and moves into it, off the interface's thread:
    /// with `continued`, a fork of the session (named `name`) goes on there;
    /// else the next session the interface creates starts there.
    pub(super) fn enter_new_worktree(
        &mut self,
        continued: bool,
        name: Option<String>,
    ) -> Result<(), String> {
        let source = if continued {
            Some(self.current()?)
        } else {
            None
        };
        let agent = self.agent.clone();
        let backend = self.backend.clone();
        let runtime = self.runtime.clone();
        let app_event_tx = self.app_event_tx.clone();
        std::thread::spawn(move || {
            let sink = EventSink(app_event_tx.clone());
            let reply = match enter_worktree(&agent, &backend, &runtime, &sink, source, name) {
                Ok(entered) => AgentReply::EnteredWorktree(entered),
                Err(error) => {
                    AgentReply::Update(Box::new(TurnUpdate::Session(SessionReply::Failed {
                        command: "worktree",
                        error,
                    })))
                }
            };
            app_event_tx.send(AppEvent::AgentReply(reply));
        });
        Ok(())
    }

    /// The interface is in the new worktree: the fork is shown, or no
    /// session until the next one, which is bound to the worktree.
    pub(super) fn entered_worktree(&mut self, entered: EnteredWorktree) -> Option<TurnUpdate> {
        self.pending_title = None;
        match entered.fork {
            Some(fork) => {
                let opened = self
                    .open(fork)
                    .map(|opened| self.reply(AgentReply::SessionOpened(opened)));
                let shown = match opened {
                    Ok(Some(update)) => AgentReply::Update(Box::new(update)),
                    Ok(None) => return None,
                    Err(error) => AgentReply::Failed(error),
                };
                self.app_event_tx.send(AppEvent::AgentReply(shown));
            }
            None => {
                self.pending_worktree = Some(entered.path.clone());
                let model = self.model.clone();
                let backend = self.backend.clone();
                self.spawn(move |_| async move {
                    Ok(Some(AgentReply::SessionOpened(
                        no_session(backend.as_ref(), model).await,
                    )))
                });
            }
        }
        Some(TurnUpdate::Session(SessionReply::WorktreeEntered {
            path: entered.path,
            roots: entered.roots,
            continued: entered.fork.is_some(),
        }))
    }

    pub(super) fn list_worktrees(&self) {
        self.spawn_session_call("worktree", |agent| async move {
            agent
                .worktree_list()
                .await
                .map(SessionReply::Worktrees)
                .map_err(|error| worktree_error("the worktrees were not listed", error.to_string()))
        });
    }

    pub(super) fn remove_worktree(&self, path: PathBuf) {
        self.spawn_session_call("worktree", |agent| async move {
            agent
                .worktree_remove(path.clone())
                .await
                .map(|()| SessionReply::WorktreeRemoved(path))
                .map_err(|error| worktree_error("the worktree was not removed", error.to_string()))
        });
    }
}

/// Makes the worktree, forks the session into it when there is one, and
/// moves the working directory there. A worktree made before a later step
/// failed is kept, and the failure says where (Codex's retained checkout).
fn enter_worktree(
    agent: &AgentHandle,
    backend: &Arc<dyn super::backend::AgentBackend>,
    runtime: &Arc<AgentRuntime>,
    sink: &EventSink,
    source: Option<AgentSessionRuntimeSnapshot>,
    name: Option<String>,
) -> Result<EnteredWorktree, String> {
    let backend = backend.clone();
    // The worktree is made where the session runs: a peer's machine when one
    // is driven, and this one otherwise.
    let worktree = block_on(agent, |_agent| async move {
        backend.worktree_create(None).await
    })?
    .map_err(|error| worktree_error("no worktree was made", error))?;
    let path = worktree.path;
    let kept = |error: String| {
        format!(
            "{error}; the new worktree {} is kept (/worktree, Browse worktrees, removes it)",
            path.display()
        )
    };
    let fork = match source {
        Some(session) => {
            let (fork, _) = fork_at_head(agent, sink, &session, name).map_err(kept)?;
            let bound = path.clone();
            block_on(agent, |agent| async move {
                agent.worktree_bind(bound, fork).await
            })
            .map_err(kept)?
            .map_err(|error| {
                kept(worktree_error(
                    "the fork was not bound to it",
                    error.to_string(),
                ))
            })?;
            Some(fork)
        }
        None => None,
    };
    let roots = runtime
        .set_working_directory(&path)
        .map_err(|error| kept(format!("the working directory was not changed: {error}")))?;
    Ok(EnteredWorktree {
        path,
        roots: roots.into_vec(),
        fork,
    })
}

/// Runs `call` on the Agent's runtime and waits for it, from a thread of
/// the interface's own.
fn block_on<T, F>(agent: &AgentHandle, call: impl FnOnce(AgentHandle) -> F) -> Result<T, String>
where
    F: std::future::Future<Output = T> + Send + 'static,
    T: Send + 'static,
{
    agent
        .runtime()
        .block_on(call(agent.clone()))
        .map_err(|failure| failure.to_string())
}

/// Waits on `call` from a caller that must stay synchronous. The Agent's
/// runtime carries it, as it carries every call into the Agent.
pub(crate) fn block_on_backend<T, F, Fut>(agent: &AgentHandle, call: F) -> Result<T, String>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = Result<T, String>> + Send + 'static,
    T: Send + 'static,
{
    agent
        .runtime()
        .block_on(call())
        .map_err(|failure| failure.to_string())?
}

/// A worktree call's failure; without the `worktree` row, why it is down.
/// Why a worktree call could not be made. A backend answers with a message
/// already, which for a local one is the facade's own wording.
fn worktree_error(what: &str, error: String) -> String {
    format!("{what}: {error}")
}

/// Whether `directory` or a directory above it holds `.git` (a directory,
/// or a worktree's file).
fn in_git_repository(directory: &Path) -> bool {
    directory
        .ancestors()
        .any(|directory| directory.join(".git").exists())
}
