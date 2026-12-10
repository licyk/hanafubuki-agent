//! `/cd`, `/worktree` and `/fork`'s worktree choice onto the facade: the
//! standalone runtime's `set_working_directory`, and the worktree calls
//! (`worktree_create`, `worktree_list`, `worktree_bind`,
//! `worktree_remove`), which the `worktree` plugin row serves. Moving the
//! working directory blocks, so it runs on a thread of its own.

use std::path::PathBuf;

use hanafubuki_agent_session_types::AgentSessionId;

use super::commands::no_session;
use super::{AgentBridge, AgentReply, SessionCall, SessionReply, TurnUpdate};
use crate::app_event::AppEvent;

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
        self.spawn(async move {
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
                parent: None,
                entries: Vec::new(),
                error: Some("there is no working directory to browse from".to_string()),
                label: self.backend.label(),
            });
        };
        let backend = self.backend.clone();
        let asked = path.clone();
        let (path, parent, entries, error) = match block_on_backend(&self.io, move || async move {
            backend.list_directories(asked).await
        }) {
            Ok(list) => (
                PathBuf::from(list.path),
                list.parent.map(PathBuf::from),
                list.entries,
                None,
            ),
            // An unreadable directory is reported as one, not as an empty
            // one: the picker would otherwise look like a directory with
            // nothing in it.
            Err(error) => (path, None, Vec::new(), Some(error)),
        };
        Ok(SessionReply::Directories {
            path,
            parent,
            entries,
            error,
            label: self.backend.label(),
        })
    }

    /// Makes `path` the working directory, off the interface's thread.
    pub(super) fn change_directory(&mut self, path: PathBuf) {
        self.pending_worktree = None;
        if !self.backend.is_remote() {
            let backend = self.backend.clone();
            self.spawn_session_call("cd", async move {
                tokio::task::spawn_blocking(move || backend.prepare_worktree_directory(path))
                    .await
                    .map_err(|e| e.to_string())?
                    .map(SessionReply::DirectoryChanged)
                    .map_err(|e| format!("the working directory was not changed: {e}"))
            });
            return;
        }
        // A peer's workspace is a session's, so a `/cd` with no session yet
        // has nothing to move. It is remembered and applied when the session
        // is created, and the interface shows it at once — `/cd` is an
        // immediate command, and a person who typed it should see the change
        // rather than wait for a session to exist.
        let Some(session_id) = self.session_id else {
            let backend = self.backend.clone();
            let cwd = self.workspace_cwd();
            let path = match block_on_backend(&self.io, move || async move {
                backend.resolve_directory(cwd, path).await
            }) {
                Ok(path) => PathBuf::from(path),
                Err(e) => {
                    self.app_event_tx
                        .send(AppEvent::AgentReply(AgentReply::Failed(format!(
                            "/cd: the working directory was not changed: {e}"
                        ))));
                    return;
                }
            };
            self.pending_remote_workspace = Some(path.clone());
            self.app_event_tx
                .send(AppEvent::AgentReply(AgentReply::Update(Box::new(
                    super::sessions::reply(SessionReply::DirectoryChanged(vec![path])),
                ))));
            return;
        };
        let backend = self.backend.clone();
        let io = self.io.clone();
        let app_event_tx = self.app_event_tx.clone();
        std::thread::spawn(move || {
            let done = super::workspace::block_on_backend(&io, {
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
        let backend = self.backend.clone();
        let session = self.session_id;
        block_on_backend(&self.io, move || async move {
            backend.worktree_availability(session).await
        })
        .unwrap_or_else(Some)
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
        let source = self.session_id;
        if continued && source.is_none() {
            return Err("there is no conversation to continue".into());
        }
        let backend = self.backend.clone();
        self.spawn(async move {
            let reply = match enter_worktree(backend.as_ref(), source, continued, name).await {
                Ok(entered) => AgentReply::EnteredWorktree(entered),
                Err(error) => {
                    AgentReply::Update(Box::new(TurnUpdate::Session(SessionReply::Failed {
                        command: "worktree",
                        error,
                    })))
                }
            };
            Ok(Some(reply))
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
                self.pending_remote_workspace =
                    self.backend.is_remote().then(|| entered.path.clone());
                let model = self.model.clone();
                let backend = self.backend.clone();
                self.spawn(async move {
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
        let backend = self.backend.clone();
        let session = self.session_id;
        self.spawn_session_call("worktree", async move {
            backend
                .worktree_list(session)
                .await
                .map(SessionReply::Worktrees)
                .map_err(|error| worktree_error("the worktrees were not listed", error.to_string()))
        });
    }

    pub(super) fn remove_worktree(&self, path: PathBuf) {
        let backend = self.backend.clone();
        let session = self.session_id;
        self.spawn_session_call("worktree", async move {
            backend
                .worktree_remove(session, path.clone())
                .await
                .map(|()| SessionReply::WorktreeRemoved(path))
                .map_err(|error| worktree_error("the worktree was not removed", error.to_string()))
        });
    }
}

/// Makes the worktree, forks the session into it when there is one, and
/// moves the working directory there. A worktree made before a later step
/// failed is kept, and the failure says where (Codex's retained checkout).
async fn enter_worktree(
    backend: &dyn super::backend::AgentBackend,
    source: Option<AgentSessionId>,
    continued: bool,
    name: Option<String>,
) -> Result<EnteredWorktree, String> {
    let path = backend
        .worktree_create(source)
        .await
        .map_err(|e| worktree_error("no worktree was made", e))?
        .path;
    let kept = |why: String| {
        format!(
            "{why}; the new worktree {} is kept (/worktree, Browse worktrees, removes it)",
            path.display()
        )
    };
    let (fork, roots) = if let Some(parent) = source.filter(|_| continued) {
        let fork = backend.fork_at_head(parent).await.map_err(kept)?;
        if let Some(title) = name {
            let snapshot = backend.read_snapshot(fork).await.map_err(kept)?;
            backend
                .rename_session(
                    hanafubuki_agent_session_types::AgentSessionTitleRenameRequest {
                        session_id: fork,
                        generation: snapshot.generation,
                        revision: snapshot.revision,
                        title,
                    },
                )
                .await
                .map_err(kept)?;
        }
        backend
            .worktree_bind(fork, path.clone())
            .await
            .map_err(kept)?;
        let roots = backend
            .set_working_directory(fork, path.clone())
            .await
            .map_err(kept)?;
        (Some(fork), roots)
    } else {
        (
            None,
            backend
                .prepare_worktree_directory(path.clone())
                .map_err(kept)?,
        )
    };
    Ok(EnteredWorktree { path, roots, fork })
}

/// Waits on `call` from a caller that must stay synchronous. The Agent's
/// runtime carries it, as it carries every call into the Agent.
pub(crate) fn block_on_backend<T, F, Fut>(
    io: &hanafubuki_agent_runtime::ContainedRuntime,
    call: F,
) -> Result<T, String>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = Result<T, String>> + Send + 'static,
    T: Send + 'static,
{
    io.block_on(call()).map_err(|failure| failure.to_string())?
}

/// A worktree call's failure; without the `worktree` row, why it is down.
/// Why a worktree call could not be made. A backend answers with a message
/// already, which for a local one is the facade's own wording.
fn worktree_error(what: &str, error: String) -> String {
    format!("{what}: {error}")
}
