//! The session commands onto the facade's calls: renaming (and the
//! suggested title), archiving, deleting, forking, clearing, exporting,
//! the last answer `/copy` offers, the recap, the background terminals,
//! the workspace roots, and the permission mode and the working directory
//! (`permissions`, `workspace`). What a call found comes back as a
//! [`SessionReply`] for the command that asked; a failure names that
//! command.

use std::path::{Path, PathBuf};

use hanafubuki_agent_client_types::{AgentRecap, AgentWorktree};
use hanafubuki_agent_execution::AgentBackgroundTerminalSnapshot;
use hanafubuki_agent_foundation::agent_settings::{AgentPermissionMode, AgentSandboxMode};
use hanafubuki_agent_session_types::{
    AgentCompressionStatus, AgentSessionId, AgentSessionTitleRenameRequest,
};

use super::commands::no_session;
use super::permissions::DeniedAction;
use super::{AgentBridge, AgentReply, TurnUpdate};
use crate::app_event::AppEvent;
use crate::resume_picker::ArchiveRequest;

/// What the session commands ask of the Agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SessionCall {
    /// `/remote [url]`: drive the Agent another installation serves, or with
    /// no argument say which one this interface is driving and stop.
    Remote(Option<String>),
    /// `/rename`'s prompt: the current title at once, then a suggestion.
    RenamePrompt,
    Rename(String),
    Archive,
    Delete,
    /// A fork of the session at its head, shown from then on; named when a
    /// name is given. Where a worktree can be made, the choice of where it
    /// runs comes first.
    Fork(Option<String>),
    /// A fork in the working directory, without the choice.
    ForkHere(Option<String>),
    /// No session, as `/new`; the session the next message creates gets
    /// the name.
    Clear(Option<String>),
    /// The file `/export` offers to save into.
    ExportPath,
    Export(ExportDestination),
    /// The session's last answer, for `/copy`.
    LastAnswer,
    CopyAnswer,
    Recap,
    AdvisorManual(String),
    AdvisorStats,
    AdvisorActive(bool),
    /// `/compression`: the panel, or with `cache` the cache report.
    Compression {
        cache: bool,
    },
    Terminals,
    StopTerminals,
    Roots,
    /// `/permissions`: the session's own mode and the configured one, and
    /// the sandbox in effect.
    PermissionModes,
    SetupWindowsSandbox,
    SetPermissionMode(AgentPermissionMode),
    /// A preset: the session's permission mode and sandbox mode.
    SetPreset(AgentPermissionMode, AgentSandboxMode),
    /// The denials `/approve` offers.
    Denials,
    /// Approves the denial with this review id.
    ApproveDenial(String),
    /// `/cd`: the path as typed, a relative one read against the working
    /// directory.
    ChangeDirectory(PathBuf),
    /// `/cd` with no path hops between directories: the directories `path`
    /// holds, for the picker; `None` is the one the session works in, which
    /// only the Agent that runs it knows — a peer's path cannot be typed
    /// from here.
    ListDirectories(Option<PathBuf>),
    /// `/worktree`'s menu, where a worktree can be made.
    WorktreeMenu,
    /// A new worktree to move into: with `continued`, a fork of the session
    /// (named `name`) goes on there; else the next session starts there.
    EnterWorktree {
        continued: bool,
        name: Option<String>,
    },
    ListWorktrees,
    RemoveWorktree(PathBuf),
}

/// Where `/export` puts the conversation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ExportDestination {
    Clipboard,
    /// A file, as typed: a relative path is read against the first
    /// workspace root.
    File(PathBuf),
}

/// What the Agent answered a session command.
#[derive(Debug)]
pub(crate) enum SessionReply {
    /// The session's title, for `/rename`'s prompt.
    Title(Option<String>),
    /// The model's suggestion; `None` when there is none (the feature is
    /// off, the conversation is empty).
    TitleSuggestion(Option<String>),
    Renamed(String),
    Archived,
    Deleted,
    Forked(Option<String>),
    /// `<first root>/hanafubuki-agent-session-<id>.md`.
    ExportPath(PathBuf),
    /// The conversation as Markdown, for the clipboard.
    ExportedText(String),
    ExportedFile(PathBuf),
    LastAnswer(Option<String>),
    CopyAnswer(Option<String>),
    Recap(AgentRecap),
    AdvisorMessage(String),
    AdvisorStats(hanafubuki_agent_client_types::AdvisorStats),
    Endpoint(String),
    /// The session's hierarchical compression; `None` when it has none.
    Compression {
        status: Option<Box<AgentCompressionStatus>>,
        cache: bool,
    },
    Terminals(Vec<AgentBackgroundTerminalSnapshot>),
    TerminalsStopped {
        stopped: usize,
        failed: Vec<String>,
    },
    Roots(Vec<PathBuf>),
    /// The directories of the path `/cd`'s picker asked about.
    Directories {
        path: PathBuf,
        parent: Option<PathBuf>,
        entries: Vec<hanafubuki_agent_app_server_protocol::FsEntry>,
        error: Option<String>,
        /// Whose directories these are: a peer's paths are not this
        /// machine's, and a picker that did not say so would be an invitation
        /// to change the wrong machine.
        label: String,
    },
    /// A worktree can be made: `/fork` asks where the fork runs.
    ForkChoice(Option<String>),
    PermissionModes {
        session: Option<AgentPermissionMode>,
        configured: AgentPermissionMode,
        /// The session's sandbox mode, else the configured one, else the
        /// platform's default.
        sandbox: AgentSandboxMode,
        /// Whether this machine can give a sandbox.
        windows_setup: bool,
        sandbox_available: bool,
        sandbox_reason: Option<String>,
    },
    WindowsSandboxReady,
    PermissionModeSet(AgentPermissionMode),
    PresetSet(AgentPermissionMode, AgentSandboxMode),
    /// The session's latest denials, newest first.
    Denials(Vec<DeniedAction>),
    /// The summary of the action approved.
    Approved(String),
    /// The workspace roots after `/cd`.
    DirectoryChanged(Vec<PathBuf>),
    WorktreeMenu {
        /// There is a session to continue.
        conversation: bool,
    },
    /// The working directory moved into the new worktree at `path`.
    WorktreeEntered {
        path: PathBuf,
        roots: Vec<PathBuf>,
        continued: bool,
    },
    Worktrees(Vec<AgentWorktree>),
    WorktreeRemoved(PathBuf),
    /// `command`'s call failed.
    Failed {
        command: &'static str,
        error: String,
    },
}

impl SessionCall {
    /// The command whose call this is.
    fn command(&self) -> &'static str {
        match self {
            Self::Remote(_) => "remote",
            Self::RenamePrompt | Self::Rename(_) => "rename",
            Self::Archive => "archive",
            Self::Delete => "delete",
            Self::Fork(_) | Self::ForkHere(_) => "fork",
            Self::Clear(_) => "clear",
            Self::ExportPath | Self::Export(_) => "export",
            Self::LastAnswer | Self::CopyAnswer => "copy",
            Self::Recap => "recap",
            Self::AdvisorStats => "advisor-stats",
            Self::AdvisorManual(_) => "advisor-manual",
            Self::AdvisorActive(true) => "advisor",
            Self::AdvisorActive(false) => "advisor-off",
            Self::Compression { .. } => "compression",
            Self::Terminals => "ps",
            Self::StopTerminals => "stop",
            Self::Roots => "pwd",
            Self::PermissionModes | Self::SetPermissionMode(_) | Self::SetPreset(..) => {
                "permissions"
            }
            Self::SetupWindowsSandbox => "setup-default-sandbox",
            Self::Denials | Self::ApproveDenial(_) => "approve",
            Self::ChangeDirectory(_) | Self::ListDirectories(_) => "cd",
            Self::WorktreeMenu
            | Self::EnterWorktree { .. }
            | Self::ListWorktrees
            | Self::RemoveWorktree(_) => "worktree",
        }
    }
}

impl SessionReply {
    /// The working directory this reply moved to, if it moved it.
    pub(crate) fn working_directory(&self) -> Option<&Path> {
        match self {
            Self::DirectoryChanged(roots) | Self::WorktreeEntered { roots, .. } => {
                roots.first().map(PathBuf::as_path)
            }
            _ => None,
        }
    }
}

impl AgentBridge {
    fn consult_advisor(&self, question: String) -> Result<Option<TurnUpdate>, String> {
        let id = self.current_id()?;
        let backend = self.backend.clone();
        self.spawn_session_call("advisor-manual", async move {
            let answer = backend
                .consult_advisor(id, question)
                .await
                .map_err(|e| e.to_string())?;
            let usage = answer
                .usage
                .as_ref()
                .map(|u| format!(" · {} in / {} out", u.input_tokens, u.output_tokens))
                .unwrap_or_default();
            let scout = answer
                .scout_usage
                .as_ref()
                .map(|u| format!(" · Scout {} in / {} out", u.input_tokens, u.output_tokens))
                .unwrap_or_default();
            Ok(SessionReply::AdvisorMessage(format!(
                "Advisor ({}/{}){usage}{scout}\n{}",
                answer.provider, answer.model, answer.text
            )))
        });
        Ok(None)
    }

    fn activate_advisor(&self, active: bool) -> Result<Option<TurnUpdate>, String> {
        let id = self.current_id()?;
        let backend = self.backend.clone();
        self.spawn_session_call(if active { "advisor" } else { "advisor-off" }, async move {
            backend
                .set_advisor_active(id, active)
                .await
                .map_err(|e| e.to_string())?;
            Ok(SessionReply::AdvisorMessage(
                if active {
                    "Advisor activated."
                } else {
                    "Advisor deactivated."
                }
                .into(),
            ))
        });
        Ok(None)
    }

    pub(super) fn session_call(&mut self, call: SessionCall) -> Option<TurnUpdate> {
        let command = call.command();
        let rename = match &call {
            SessionCall::Rename(title) => Some(title.clone()),
            _ => None,
        };
        self.run_session_call(call).unwrap_or_else(|error| {
            Some(match rename {
                Some(title) => TurnUpdate::RenameFailed { title, error },
                None => reply(SessionReply::Failed { command, error }),
            })
        })
    }

    /// Runs `call`: what it found at once, or `None` when its answer comes
    /// back as a reply.
    fn run_session_call(&mut self, call: SessionCall) -> Result<Option<TurnUpdate>, String> {
        let update = match call {
            SessionCall::RenamePrompt => {
                let session = self.current()?;
                let title = session.title.map(|title| title.value);
                let backend = self.backend.clone();
                self.spawn_session_call("rename", async move {
                    // Without a suggestion (the feature is off, the
                    // conversation is empty) the prompt goes on without one.
                    let suggestion = backend.suggest_title(session.id).await.ok();
                    Ok(SessionReply::TitleSuggestion(suggestion))
                });
                reply(SessionReply::Title(title))
            }
            SessionCall::Rename(title) => {
                let session = self.current()?;
                let backend = self.backend.clone();
                let renamed = super::workspace::block_on_backend(&self.io, move || async move {
                    backend
                        .rename_session(AgentSessionTitleRenameRequest {
                            session_id: session.id,
                            generation: session.generation,
                            revision: session.revision,
                            title,
                        })
                        .await
                })
                .map_err(|error| format!("the session was not renamed: {error}"))?;
                let title = renamed.title.map(|title| title.value).unwrap_or_default();
                reply(SessionReply::Renamed(title))
            }
            SessionCall::Archive | SessionCall::Delete => {
                self.leave_session(call == SessionCall::Archive)?;
                return Ok(None);
            }
            SessionCall::Fork(name)
                if self.session_id.is_some() && self.worktrees_unavailable().is_none() =>
            {
                reply(SessionReply::ForkChoice(name))
            }
            SessionCall::Fork(name) | SessionCall::ForkHere(name) => return self.fork(name),
            SessionCall::Clear(name) => {
                self.remember_permissions()?;
                self.pending_title = name;
                let model = self.model.clone();
                let backend = self.backend.clone();
                self.spawn(async move {
                    Ok(Some(AgentReply::SessionOpened(Box::new(
                        no_session(backend.as_ref(), model).await,
                    ))))
                });
                return Ok(Some(TurnUpdate::Switching));
            }
            SessionCall::ExportPath => {
                let id = self.current_id()?;
                let backend = self.backend.clone();
                self.spawn_session_call("export", async move {
                    backend.export_path(id).await.map(SessionReply::ExportPath)
                });
                return Ok(None);
            }
            SessionCall::Export(destination) => {
                let id = self.current_id()?;
                let backend = self.backend.clone();
                self.spawn_session_call("export", async move {
                    match destination {
                        ExportDestination::Clipboard => backend
                            .export_text(id)
                            .await
                            .map(SessionReply::ExportedText),
                        ExportDestination::File(path) => backend
                            .export_file(id, path)
                            .await
                            .map(SessionReply::ExportedFile),
                    }
                });
                return Ok(None);
            }
            kind @ (SessionCall::LastAnswer | SessionCall::CopyAnswer) => {
                let result = if kind == SessionCall::CopyAnswer {
                    SessionReply::CopyAnswer
                } else {
                    SessionReply::LastAnswer
                };
                let Some(id) = self.session_id else {
                    return Ok(Some(reply(result(None))));
                };
                let backend = self.backend.clone();
                self.spawn_session_call("copy", async move {
                    backend.last_answer(id).await.map(result)
                });
                return Ok(None);
            }
            SessionCall::AdvisorStats => {
                let backend = self.backend.clone();
                self.spawn_session_call("advisor-stats", async move {
                    let s = backend.advisor_stats().await?;
                    Ok(SessionReply::AdvisorStats(s))
                });
                return Ok(None);
            }
            SessionCall::AdvisorManual(question) => return self.consult_advisor(question),
            SessionCall::AdvisorActive(active) => return self.activate_advisor(active),
            SessionCall::Remote(url) => return Ok(self.remote(url)),
            SessionCall::Recap => {
                let session_id = self.current_id()?;
                let backend = self.backend.clone();
                self.spawn_session_call("recap", async move {
                    backend.recap(session_id).await.map(SessionReply::Recap)
                });
                return Ok(None);
            }
            SessionCall::Compression { cache } => {
                let Some(session_id) = self.session_id else {
                    return Ok(Some(reply(SessionReply::Compression {
                        status: None,
                        cache,
                    })));
                };
                let backend = self.backend.clone();
                self.spawn_session_call("compression", async move {
                    let status = backend.compression(session_id).await?;
                    Ok(SessionReply::Compression {
                        status: status.map(Box::new),
                        cache,
                    })
                });
                return Ok(None);
            }
            SessionCall::Terminals => {
                let Some(session_id) = self.session_id else {
                    return Ok(Some(reply(SessionReply::Terminals(Vec::new()))));
                };
                let backend = self.backend.clone();
                self.spawn_session_call("ps", async move {
                    backend
                        .terminals(session_id)
                        .await
                        .map(SessionReply::Terminals)
                });
                return Ok(None);
            }
            SessionCall::StopTerminals => {
                let session_id = self.current_id()?;
                let backend = self.backend.clone();
                self.spawn_session_call("stop", async move {
                    let outcome = backend.stop_terminals(session_id).await?;
                    Ok(SessionReply::TerminalsStopped {
                        stopped: outcome.disposed.len(),
                        failed: outcome
                            .retained
                            .into_iter()
                            .map(|failure| failure.message)
                            .collect(),
                    })
                });
                return Ok(None);
            }
            SessionCall::Roots | SessionCall::ListDirectories(_) => {
                return self.workspace_reply(call)
            }
            SessionCall::PermissionModes => {
                self.permission_modes()?;
                return Ok(None);
            }
            SessionCall::SetPermissionMode(mode) => {
                self.set_permission_mode(mode);
                return Ok(None);
            }
            SessionCall::SetPreset(mode, sandbox) => {
                self.set_preset(mode, sandbox);
                return Ok(None);
            }
            SessionCall::SetupWindowsSandbox => {
                self.setup_windows_sandbox();
                return Ok(None);
            }
            SessionCall::Denials => self.denials(),
            SessionCall::ApproveDenial(review_id) => {
                self.approve_denial(review_id);
                return Ok(None);
            }
            SessionCall::ChangeDirectory(_) => return self.workspace_reply(call),
            SessionCall::WorktreeMenu => self.worktree_menu()?,
            SessionCall::EnterWorktree { continued, name } => {
                self.enter_new_worktree(continued, name)?;
                return Ok(None);
            }
            SessionCall::ListWorktrees => {
                self.list_worktrees();
                return Ok(None);
            }
            SessionCall::RemoveWorktree(path) => {
                self.remove_worktree(path);
                return Ok(None);
            }
        };
        Ok(Some(update))
    }

    /// Archives or deletes the session, off the Agent's runtime (it waits
    /// for the session's background terminals), then shows none (as
    /// `/new`); the command says so once it does.
    fn leave_session(&mut self, archive: bool) -> Result<(), String> {
        let session = self.current()?;
        if archive && self.app_event_tx.is_second() {
            if session.ephemeral
                || session.origin != Some(hanafubuki_agent_session_types::AgentSessionOrigin::Side)
            {
                return Err("Only saved side conversations can be archived here.".into());
            }
            self.close_side(session.id, true);
            return Ok(());
        }
        if self.review_running() {
            return Err("Cancel the active review with /review cancel before archiving.".into());
        }
        // The session still exists here, so its preset is read before the
        // next one is made: the same rule `/new` and `/clear` follow.
        self.remember_permissions()?;
        let model = self.model.clone();
        // The session is archived or deleted where it runs, then the
        // interface shows none, as `/new` does.
        let backend = self.backend.clone();
        self.spawn(async move {
            let done = if archive {
                if let Some(turn) = session.turn.filter(|t| !t.phase.is_terminal()) {
                    // The server acknowledges cancellation after the terminal state is durable.
                    backend.cancel_turn(session.id, turn.id, turn.generation).await
                        .map_err(|error| format!("The session was not archived because stopping the turn failed: {error}"))?;
                }
                backend
                    .archive_session(session.id)
                    .await
                    .map(|_| SessionReply::Archived)
                    .map_err(|error| format!("the session was not archived: {error}"))
            } else {
                backend
                    .delete_session(session.id)
                    .await
                    .map(|_| SessionReply::Deleted)
                    .map_err(|error| format!("the session was not deleted: {error}"))
            };
            match done {
                Ok(done) => {
                    let opened = no_session(backend.as_ref(), model).await;
                    Ok(Some(AgentReply::SessionLeft(session.id, Box::new((opened, done)))))
                }
                Err(error) => {
                    let command = if archive { "archive" } else { "delete" };
                    Ok(Some(AgentReply::Update(Box::new(reply(
                        SessionReply::Failed { command, error },
                    )))))
                }
            }
        });
        Ok(())
    }

    /// Forks the session at its head and shows the fork, named `name` when
    /// one is given; the command says so once it is shown.
    fn fork(&mut self, name: Option<String>) -> Result<Option<TurnUpdate>, String> {
        let session = self.current()?;
        // The fork is made where the session runs, then opened: its id is the
        // driven Agent's, handed back under this interface's numbering.
        let backend = self.backend.clone();
        let fork = super::workspace::block_on_backend(&self.io, move || async move {
            backend.fork_at_head(session.id).await
        })?;
        let named = match name {
            Some(name) => {
                let renamed = super::workspace::block_on_backend(&self.io, {
                    let backend = self.backend.clone();
                    move || async move {
                        let session = backend.read_snapshot(fork).await?;
                        backend
                            .rename_session(
                                hanafubuki_agent_session_types::AgentSessionTitleRenameRequest {
                                    session_id: session.id,
                                    generation: session.generation,
                                    revision: session.revision,
                                    title: name,
                                },
                            )
                            .await
                            .map(|summary| summary.title.map(|title| title.value))
                    }
                });
                match renamed {
                    Ok(named) => named,
                    Err(error) => return Err(format!("the fork was made but not named: {error}")),
                }
            }
            None => None,
        };
        self.pending_title = None;
        let opened = self.open(fork)?;
        let forked = reply(SessionReply::Forked(named));
        self.app_event_tx
            .send(AppEvent::AgentReply(AgentReply::Update(Box::new(forked))));
        Ok(self.reply(AgentReply::SessionOpened(Box::new(opened))))
    }

    /// Archives (or restores) a session the resume picker lists, at its
    /// generation and revision as they are now.
    pub(crate) fn set_archived(&self, request: ArchiveRequest) -> Result<(), String> {
        let backend = self.backend.clone();
        super::workspace::block_on_backend(&self.io, move || async move {
            archive(backend.as_ref(), request).await
        })
    }

    pub(crate) fn picker(&self, startup: bool) -> crate::resume_picker::ResumePicker {
        use crate::resume_picker::ResumePicker;
        if self.session_id.is_none() {
            if let Some(root) = self
                .pending_remote_workspace
                .as_ref()
                .or_else(|| self.launch_roots.first())
            {
                return ResumePicker::new(startup, None, Some(root.display().to_string()));
            }
        }
        ResumePicker::new(startup, self.session_id, None).resolve_directory()
    }

    pub(crate) fn load_picker(&self, token: uuid::Uuid, request: crate::resume_picker::Request) {
        use crate::resume_picker::{Reply, Request};
        let backend = self.backend.clone();
        let session = self.session_id;
        let sender = self.app_event_tx.for_backend(&backend);
        self.io.handle().spawn(async move {
            let reply = match request {
                Request::Directory => Reply::Directory(
                    backend
                        .workspace_roots(session)
                        .await
                        .map(|roots| roots.first().map(|root| root.display().to_string())),
                ),
                Request::Page(query) => Reply::Page(
                    backend
                        .list_sessions(query)
                        .await
                        .map_err(|error| format!("the sessions were not listed: {error}")),
                ),
                Request::Archive(change) => {
                    Reply::Archived(change, archive(backend.as_ref(), change).await)
                }
            };
            sender.send(AppEvent::ResumePickerReply(token, reply));
        });
    }

    pub(super) fn current_id(&self) -> Result<AgentSessionId, String> {
        self.session_id
            .ok_or_else(|| "there is no session yet".to_string())
    }

    /// Runs `call` on the Agent's runtime; what it found, or its failure,
    /// comes back as `command`'s reply.
    pub(super) fn spawn_session_call<F>(&self, command: &'static str, call: F)
    where
        F: std::future::Future<Output = Result<SessionReply, String>> + Send + 'static,
    {
        self.spawn(async move {
            let done = call
                .await
                .unwrap_or_else(|error| SessionReply::Failed { command, error });
            Ok(Some(AgentReply::Update(Box::new(reply(done)))))
        });
    }
}

pub(super) fn reply(reply: SessionReply) -> TurnUpdate {
    TurnUpdate::Session(reply)
}

async fn archive(
    backend: &dyn super::backend::AgentBackend,
    request: ArchiveRequest,
) -> Result<(), String> {
    let id = request.session_id;
    backend.load_session(id, 1).await?;
    if request.archive {
        backend.archive_session(id).await
    } else {
        backend.restore_session(id).await
    }
}
