//! The slash commands that ask something of the Agent, each onto the
//! facade's calls: no session (`/new`) or a reopened one, compaction, the
//! model (and through `effort.rs` its reasoning effort) and the mode of the
//! session, and what `/status`, `/context`, `/mcp` and `/skills` report; and the creation of the session the interface drives.
//! A call that waits runs on the Agent's runtime; one that does not runs
//! here.

use std::path::PathBuf;

use hanafubuki_agent_foundation::agent_settings::AgentPermissionMode;
use hanafubuki_agent_model_api::ModelMetadata;
use hanafubuki_agent_session_types::{
    AgentHistorySortDirection, AgentSessionId, AgentSessionLifecycle, AgentSessionListRequest,
    AgentSessionMode, AgentSessionPage, AgentSessionRuntimeSnapshot,
    AgentSessionTitleRenameRequest, AgentTranscriptPageRequest,
};
use hanafubuki_agent_settings_types::AgentResumeCwd;

use super::{
    setup_needed, AgentBridge, AgentReply, OlderTranscript, OpenedSession, ReplayedItem,
    SetupNeeded, TurnUpdate,
};
use crate::app_event::{AgentCommand, AppEvent, Op};

/// How many of a reopened session's latest transcript items are replayed,
/// and how many more each earlier page holds.
pub(super) const REPLAYED_ITEMS: usize = 200;

/// What `/role` offers: the usable roles, by name with their
/// descriptions, and the session's (`None` for `default`).
#[derive(Debug)]
pub(crate) struct RoleChoices {
    pub(crate) current: Option<String>,
    pub(crate) roles: Vec<(String, String)>,
}

/// What `/status` shows.
#[derive(Debug)]
pub(crate) struct StatusReport {
    pub(crate) advisor: Option<hanafubuki_agent_client_types::AdvisorSessionStatus>,
    pub(crate) session: AgentSessionRuntimeSnapshot,
    /// The session's Provider, by its name.
    pub(crate) provider: String,
    pub(crate) permission_mode: AgentPermissionMode,
    pub(crate) roots: Vec<PathBuf>,
    /// What the session knows of its model: its window with its source,
    /// and what narrows the reasoning effort.
    pub(crate) metadata: ModelMetadata,
}

impl AgentBridge {
    fn read_status(&mut self, id: uuid::Uuid) {
        let session = self.current();
        let backend = self.backend.clone();
        self.spawn(async move {
            let result = async {
                let session = session?;
                // Everything `/status` reports is the driven Agent's.
                let modes = backend.permission_modes(session.id).await?;
                let permission_mode = match modes.permission.as_deref() {
                    Some(mode) => {
                        serde_json::from_value(serde_json::Value::String(mode.to_string()))
                            .map_err(|error| format!("the permission mode was not read: {error}"))?
                    }
                    None => backend.settings_view().await?.permission_mode,
                };
                let registry = backend.provider_registry().await?;
                let roots = backend
                    .workspace_roots(Some(session.id))
                    .await?
                    .into_iter()
                    .collect::<Vec<_>>();
                // The session's own mode, else the configured one.
                let selected = session.selected_model();
                let metadata = super::effort::selected_model_metadata(&*backend, &session).await?;
                let provider = registry
                    .providers
                    .iter()
                    .find(|provider| provider.id == selected.provider_id)
                    .map_or_else(
                        || selected.provider_id.clone(),
                        |provider| provider.display_name.clone(),
                    );
                let advisor = backend.advisor_status(session.id).await?;
                Ok(Box::new(StatusReport {
                    advisor,
                    session,
                    provider,
                    permission_mode,
                    roots,
                    metadata,
                }))
            }
            .await;
            Ok(Some(AgentReply::Update(Box::new(
                TurnUpdate::StatusReport(id, result),
            ))))
        })
    }

    pub(super) fn command(&mut self, command: AgentCommand) -> Option<TurnUpdate> {
        self.run_command(command)
            .unwrap_or_else(|message| Some(TurnUpdate::Error(message)))
    }

    /// Runs `command`: what it found at once, or `None` when its answer
    /// comes back as a reply.
    fn run_command(&mut self, command: AgentCommand) -> Result<Option<TurnUpdate>, String> {
        match command {
            AgentCommand::Diff => self.start_diff(),
            AgentCommand::ReadReport(name, id, command) => {
                let scoped = self.app_event_tx.for_report(name, id);
                let original = std::mem::replace(&mut self.app_event_tx, scoped.clone());
                let result = self.run_command(*command);
                self.app_event_tx = original;
                match result {
                    Ok(Some(update)) => {
                        scoped.send(AppEvent::AgentReply(AgentReply::Update(Box::new(update))))
                    }
                    Err(message) => scoped.send(AppEvent::AgentReply(AgentReply::Failed(message))),
                    Ok(None) => {}
                }
            }
            AgentCommand::NewSession => {
                self.remember_permissions()?;
                self.pending_title = None;
                let model = self.model.clone();
                let backend = self.backend.clone();
                self.spawn(async move {
                    Ok(Some(AgentReply::SessionOpened(
                        no_session(backend.as_ref(), model).await,
                    )))
                })
            }
            AgentCommand::Resume(session_id) => {
                // The session's tools work where it worked: the working
                // directory follows the session, as Codex's resume does,
                // unless the person said otherwise. Inside a run the
                // prompt cannot take the screen: an unset setting keeps the
                // current directory, and `/cd` moves.
                let move_to = self.resume_cwd() == Some(AgentResumeCwd::Session);
                let opened = self.open(session_id)?;
                self.enter_session_workspace(session_id, move_to)?;
                self.pending_title = None;
                return Ok(self.reply(AgentReply::SessionOpened(opened)));
            }
            AgentCommand::Compact => {
                let session = self.current()?;
                let sink = self.sink();
                let backend = self.backend.clone();
                self.spawn(async move {
                    backend
                        .compact(session.id, session.generation, session.revision, sink)
                        .await
                        .map_err(|error| format!("the conversation was not compacted: {error}"))?;
                    // The install's event showed it, as every install's does.
                    Ok(None)
                })
            }
            AgentCommand::ListModels {
                listing,
                provider_ids,
            } => return Ok(self.list_models(listing, provider_ids)),
            AgentCommand::SetModel { provider_id, model } => {
                let session = self.current()?;
                let backend = self.backend.clone();
                self.spawn(async move {
                    let session = backend
                        .set_session_model(provider_id, session, model)
                        .await
                        .map_err(|error| format!("the model was not changed: {error}"))?;
                    Ok(Some(AgentReply::Update(Box::new(
                        TurnUpdate::ModelChanged(session.selected_model().model),
                    ))))
                })
            }
            AgentCommand::ForgetLearnedModelFacts => {
                let session = self.current()?.selected_model();
                let backend = self.backend.clone();
                self.spawn(async move {
                    let forgotten = backend
                        .forget_model(session.provider_id, Some(session.model.clone()))
                        .await
                        .map_err(|error| format!("nothing was forgotten: {error}"))?;
                    Ok(Some(AgentReply::Update(Box::new(
                        TurnUpdate::LearnedModelFactsForgotten {
                            model: session.model,
                            forgotten: forgotten > 0,
                        },
                    ))))
                })
            }
            AgentCommand::ListRoles => {
                let session = self.current()?;
                // The roles are the driven Agent's: a peer offers its own.
                let backend = self.backend.clone();
                self.spawn(async move {
                    let roles = backend
                        .roles()
                        .await?
                        .into_iter()
                        .map(|role| (role.name, role.description))
                        .collect();
                    Ok(Some(AgentReply::Update(Box::new(TurnUpdate::RoleChoices(
                        RoleChoices {
                            current: session.role,
                            roles,
                        },
                    )))))
                });
                return Ok(None);
            }
            AgentCommand::SetRole(role) => {
                let session = self.current()?;
                let backend = self.backend.clone();
                self.spawn(async move {
                    let session = backend
                        .set_session_role(session, Some(role))
                        .await
                        .map_err(|error| format!("the role was not changed: {error}"))?;
                    Ok(Some(AgentReply::Update(Box::new(TurnUpdate::RoleChanged(
                        session.role,
                    )))))
                })
            }
            AgentCommand::EnterPlan(message) => return self.enter_plan(message),
            AgentCommand::ShowPlan(id) => {
                let session = self.current()?;
                if session.implementable_plan == Some(id) {
                    return self.offer_plan(session);
                }
                return Ok(None);
            }
            AgentCommand::ImplementPlan(request, target) => {
                if self.session_id != Some(request.session_id) {
                    return Ok(None);
                }
                let backend = self.backend.clone();
                let sink = self.sink();
                let accepted = super::workspace::block_on_backend(&self.io, move || async move {
                    backend.implement_plan(request, target, sink).await
                })?;
                if accepted.session_id != request.session_id {
                    return self.run_command(AgentCommand::Resume(accepted.session_id));
                }
                self.turn = Some(accepted);
                self.turn_running = true;
                return Ok(Some(TurnUpdate::ModeChanged(
                    hanafubuki_agent_session_types::AgentSessionMode::Default,
                )));
            }
            AgentCommand::SetMode(mode) => {
                let session = self.current()?;
                let backend = self.backend.clone();
                self.spawn(async move {
                    let session = backend
                        .set_session_mode(session, mode)
                        .await
                        .map_err(|error| format!("the mode was not changed: {error}"))?;
                    Ok(Some(AgentReply::Update(Box::new(TurnUpdate::ModeChanged(
                        session.mode,
                    )))))
                });
                return Ok(None);
            }
            AgentCommand::Status(id) => self.read_status(id),
            AgentCommand::Context(id) => {
                let session = self.current();
                let backend = self.backend.clone();
                self.spawn(async move {
                    let result = async {
                        let session = session?;
                        let context = backend
                            .session_context(session.id)
                            .await
                            .map_err(|error| format!("the context was not read: {error}"))?;
                        Ok(Box::new(context))
                    }
                    .await;
                    Ok(Some(AgentReply::Update(Box::new(
                        TurnUpdate::ContextReport(id, result),
                    ))))
                })
            }
            AgentCommand::ProviderModels(provider_id) => self.list_provider_models(provider_id),
            AgentCommand::Effort(call) => self.effort_call(call)?,
            AgentCommand::Mcp(call) => self.mcp_call(call),
            AgentCommand::Session(call) => return Ok(self.session_call(call)),
            AgentCommand::Review(call) => return Ok(self.review_call(call)),
            AgentCommand::Goal(call) => return Ok(self.goal_call(call)),
            AgentCommand::Hooks(call) => return Ok(self.hooks_call(call)),
            AgentCommand::Plugins(call) => return Ok(self.plugins_call(call)),
            AgentCommand::Settings(call) => self.settings_call(call),
            AgentCommand::Subagents(call) => return Ok(self.subagents_call(call)),
            AgentCommand::LoadMentions => self.load_mentions(),
            AgentCommand::SearchMentionTasks(query) => self.search_mentions(query),
            AgentCommand::Skills => {
                let backend = self.backend.clone();
                let session = self.session_id;
                self.spawn(async move {
                    let catalog = backend
                        .list_skills(session)
                        .await
                        .map_err(|error| format!("the Skills were not listed: {error}"))?;
                    Ok(Some(AgentReply::Update(Box::new(TurnUpdate::Skills(
                        catalog,
                    )))))
                });
                return Ok(None);
            }
        }
        Ok(None)
    }

    /// A page of the sessions the resume picker lists.
    pub(crate) fn list_sessions(
        &self,
        request: AgentSessionListRequest,
    ) -> Result<AgentSessionPage, String> {
        let backend = self.backend.clone();
        let page = super::workspace::block_on_backend(&self.io, move || async move {
            backend.list_sessions(request).await
        });
        page.map_err(|error| format!("the sessions were not listed: {error}"))
    }

    /// The workspace roots, the first the one relative paths are read
    /// against.
    pub(crate) fn workspace_roots(&self) -> Vec<PathBuf> {
        if self.session_id.is_none() {
            if let Some(cwd) = &self.pending_remote_workspace {
                return vec![cwd.clone()];
            }
            if !self.launch_roots.is_empty() {
                return self.launch_roots.clone();
            }
        }
        // The roots of the Agent being driven: a peer's are asked of it, so
        // everything that renders a directory (`/status`, the sidebar, the
        // header) names the machine the work happens on.
        let backend = self.backend.clone();
        let session_id = self.session_id;
        super::workspace::block_on_backend(&self.io, move || async move {
            backend.workspace_roots(session_id).await
        })
        .unwrap_or_default()
    }

    /// The working directory as a session records it: the primary root.
    pub(crate) fn workspace_cwd(&self) -> Option<String> {
        self.workspace_roots()
            .into_iter()
            .next()
            .map(|root| root.display().to_string())
    }

    /// What the interface shows before its first message creates a session.
    pub(crate) fn no_session(&self) -> Result<OpenedSession, String> {
        let backend = self.backend.clone();
        let model = self.model.clone();
        self.io
            .block_on(async move { no_session(backend.as_ref(), model).await })
            .map_err(|failure| failure.to_string())
    }

    /// Creates the session the interface drives, bound to the worktree
    /// `/worktree` moved into for it; `waiting` and what is asked until it
    /// exists are carried out then.
    pub(super) fn create_session(&mut self, waiting: Vec<Op>) {
        self.creating = Some(waiting);
        let backend = self.backend.clone();
        let model = self.model.clone();
        let role = self.role.clone();
        let roots = self
            .pending_remote_workspace
            .as_ref()
            .map(|p| vec![p.to_string_lossy().into_owned()])
            .or_else(|| {
                (!self.launch_roots.is_empty()).then(|| {
                    self.launch_roots
                        .iter()
                        .map(|p| p.to_string_lossy().into_owned())
                        .collect()
                })
            });
        let title = self.pending_title.take();
        let worktree = self.pending_worktree.take();
        let instructions_file = self.launch_instructions.clone();
        let app_event_tx = self.app_event_tx.clone();
        self.io.handle().spawn(async move {
            let reply = match backend
                .create_session(
                    AgentSessionMode::Default,
                    role,
                    model,
                    roots,
                    instructions_file,
                )
                .await
            {
                Ok(session) => {
                    if let Some(title) = title {
                        let request = AgentSessionTitleRenameRequest {
                            session_id: session.id,
                            generation: session.generation,
                            revision: session.revision,
                            title,
                        };
                        if let Err(error) = backend.rename_session(request).await {
                            let failed = format!("the session was not named: {error}");
                            app_event_tx.send(AppEvent::AgentReply(AgentReply::Failed(failed)));
                        }
                    }
                    // The worktree is made where the session runs, which is
                    // the peer's machine when one is driven.
                    if let Some(path) = worktree {
                        if let Err(error) = backend.worktree_bind(session.id, path.clone()).await {
                            let failed = format!(
                                "the session was not bound to the worktree {}: {error}",
                                path.display()
                            );
                            app_event_tx.send(AppEvent::AgentReply(AgentReply::Failed(failed)));
                        }
                    }
                    AgentReply::SessionCreated(session.id)
                }
                Err(message) => AgentReply::SessionNotCreated(message),
            };
            app_event_tx.send(AppEvent::AgentReply(reply));
        });
    }

    /// `session_id` with its latest transcript, for the chat to replay.
    pub(crate) fn open(&self, session_id: AgentSessionId) -> Result<OpenedSession, String> {
        self.open_with_snapshot(session_id)
            .map(|(opened, _)| opened)
    }

    pub(crate) fn open_at_start(
        &self,
        session_id: AgentSessionId,
        model: Option<String>,
    ) -> Result<OpenedSession, String> {
        let (mut opened, mut snapshot) = self.open_with_snapshot(session_id)?;
        if let Some(file) = self.launch_instructions.clone() {
            let backend = self.backend.clone();
            snapshot = super::workspace::block_on_backend(&self.io, move || async move {
                backend.set_instructions_file(snapshot, file).await
            })?;
        }
        if let Some(model) = model {
            let backend = self.backend.clone();
            let changed = super::workspace::block_on_backend(&self.io, move || async move {
                backend
                    .set_session_model(snapshot.provider_id.clone(), snapshot, model)
                    .await
            })?;
            opened.model = changed.model;
            opened.setup_needed.model = opened.model.is_empty();
        }
        self.apply_pending_permissions(session_id)?;
        Ok(opened)
    }

    pub(crate) fn maintenance(
        &self,
        action: crate::TuiMaintenanceAction,
    ) -> Result<hanafubuki_agent_app_server_protocol::maintenance::MaintenanceReport, String> {
        let backend = self.backend.clone();
        super::workspace::block_on_backend(&self.io, move || async move {
            backend.maintenance(action).await
        })
    }

    pub(crate) fn display_session_id(&self, number: u64) -> AgentSessionId {
        self.backend.display_session_id(number)
    }

    pub(crate) fn server_session_id(&self, id: AgentSessionId) -> Result<AgentSessionId, String> {
        self.backend.thread_id(id).map(AgentSessionId::new)
    }

    /// The working directory the session `session_id` recorded, from its
    /// summary: the primary root it was created in.
    pub(crate) fn session_cwd(&self, session_id: AgentSessionId) -> Option<String> {
        let mut request = AgentSessionListRequest {
            page_size: 100,
            lifecycle: AgentSessionLifecycle::Available,
            ..AgentSessionListRequest::default()
        };
        loop {
            let page = self.list_sessions(request.clone()).ok()?;
            if let Some(session) = page
                .sessions
                .iter()
                .find(|session| session.session_id == session_id)
            {
                return session.cwd.clone();
            }
            request.cursor = Some(page.next_cursor?);
        }
    }

    /// Moves the working directory to the one the session recorded, so the
    /// resumed session's tools work where it worked. `Ok(false)` when it
    /// already is.
    pub(crate) fn enter_session_workspace(
        &self,
        session_id: AgentSessionId,
        move_to: bool,
    ) -> Result<bool, String> {
        let Some(cwd) = self.session_cwd(session_id) else {
            return Ok(false);
        };
        if self.workspace_cwd().as_deref() == Some(cwd.as_str()) {
            return Ok(false);
        }
        if !move_to {
            return Ok(false);
        }
        let backend = self.backend.clone();
        super::workspace::block_on_backend(&self.io, move || async move {
            backend
                .set_working_directory(session_id, cwd.into())
                .await
                .map(|_| true)
        })
    }

    /// The directory a resume works in, as `tui.resumeCwd` says; `None`
    /// asks, which is what an unset setting does.
    pub(crate) fn resume_cwd(&self) -> Option<AgentResumeCwd> {
        self.tui_preferences().resume_cwd
    }

    /// The directory the session recorded, when it is not this one.
    pub(crate) fn session_workspace_elsewhere(&self, session_id: AgentSessionId) -> Option<String> {
        let cwd = self.session_cwd(session_id)?;
        (self.workspace_cwd().as_deref() != Some(cwd.as_str())).then_some(cwd)
    }

    /// [`Self::open`], with the session's state as it was read with the
    /// transcript.
    pub(crate) fn open_with_snapshot(
        &self,
        session_id: AgentSessionId,
    ) -> Result<(OpenedSession, AgentSessionRuntimeSnapshot), String> {
        let (runtime, mut page, has_model) = {
            let backend = self.backend.clone();
            let page_size = self.page_size;
            super::workspace::block_on_backend(&self.io, move || async move {
                let has_model = backend.load_session(session_id, page_size).await?;
                let runtime = backend.read_snapshot(session_id).await?;
                let side = runtime.origin
                    == Some(hanafubuki_agent_session_types::AgentSessionOrigin::Side);
                let page = backend
                    .presented_page(
                        AgentTranscriptPageRequest {
                            session_id,
                            page_size,
                            cursor: None,
                            direction: AgentHistorySortDirection::Descending,
                            // History can lag the live revision while a child turn is running.
                            through_revision: None,
                        },
                        side,
                    )
                    .await?;
                Ok((runtime, page, has_model))
            })?
        };
        let side = runtime.origin == Some(hanafubuki_agent_session_types::AgentSessionOrigin::Side);
        let work = runtime.compaction.as_ref().and_then(|snapshot| {
            super::WorkSnapshot::from_event(
                &hanafubuki_agent_session_types::AgentEventKind::CompactionUpdated {
                    compaction: snapshot.clone(),
                },
            )
        });
        super::replay::restore_latest_completion(&mut page.items, &runtime);
        let session = OpenedSession {
            running: runtime
                .turn
                .as_ref()
                .filter(|turn| !turn.phase.is_terminal())
                .map(|turn| hanafubuki_agent_session_types::AgentTurnAccepted {
                    session_id,
                    turn_id: turn.id,
                    generation: turn.generation,
                }),
            work,
            session_id: Some(session_id),
            model: runtime.model.clone(),
            mode: runtime.mode,
            transcript: page.items,
            // A session that came back from the disk of a process that is
            // gone has no transport of its own; with no default Provider to
            // give it one, the header says a model is needed, as the same
            // state does before a first message.
            setup_needed: SetupNeeded {
                provider: false,
                model: !has_model,
            },
            older: page.older_cursor.map(|cursor| OlderTranscript {
                session_id,
                cursor,
                through_revision: page.through_revision,
                side,
            }),
        };
        Ok((session, runtime))
    }

    /// The page of the transcript before `older`, oldest first, and where
    /// the page before it begins (`None` at the session's start).
    pub(crate) fn read_older_page(
        &self,
        older: &OlderTranscript,
    ) -> Result<(Vec<ReplayedItem>, Option<OlderTranscript>), String> {
        let backend = self.backend.clone();
        let side = older.side;
        let request = AgentTranscriptPageRequest {
            session_id: older.session_id,
            page_size: self.page_size,
            cursor: Some(older.cursor.clone()),
            direction: AgentHistorySortDirection::Descending,
            through_revision: Some(older.through_revision),
        };
        let page = super::workspace::block_on_backend(&self.io, move || async move {
            backend.presented_page(request, side).await
        })?;
        let next = page.older_cursor.map(|cursor| OlderTranscript {
            cursor,
            ..older.clone()
        });
        Ok((page.items, next))
    }

    /// The session as it is now, for a call that names its generation and
    /// revision.
    pub(super) fn current(&self) -> Result<AgentSessionRuntimeSnapshot, String> {
        let session_id = self
            .session_id
            .ok_or_else(|| "there is no session yet".to_string())?;
        let backend = self.backend.clone();
        super::workspace::block_on_backend(&self.io, move || async move {
            backend.read_snapshot(session_id).await
        })
    }
}

// Side chats show their own exchange; the model also reads their inherited history.

/// No session: its header names the model a new session gets, `-m`'s or
/// the model policy's (empty when the configuration cannot be read).
pub(super) async fn no_session(
    backend: &dyn super::backend::AgentBackend,
    model: Option<String>,
) -> OpenedSession {
    let registry = backend.provider_registry().await.ok();
    let setup_needed = registry
        .as_ref()
        .map(|registry| setup_needed(registry, model.is_some()))
        .unwrap_or_default();
    let model = match model {
        Some(model) => model,
        None => registry
            .map(|registry| registry.model_policy.model)
            .unwrap_or_default(),
    };
    OpenedSession {
        running: None,
        work: None,
        session_id: None,
        model,
        mode: AgentSessionMode::Default,
        transcript: Vec::new(),
        older: None,
        setup_needed,
    }
}
