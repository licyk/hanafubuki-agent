//! The slash commands that ask something of the Agent, each onto the
//! facade's calls: no session (`/new`) or a reopened one, compaction, the
//! model (and through `effort.rs` its reasoning effort) and the mode of the
//! session, and what `/status`, `/context`, `/mcp` and `/skills` report; and the creation of the session the interface drives.
//! A call that waits runs on the Agent's runtime; one that does not runs
//! here.

use std::path::PathBuf;

use hanafubuki_agent::{
    AgentHandle, AgentHistorySortDirection, AgentPermissionMode, AgentProviderRegistrySnapshot,
    AgentResumeCwd, AgentSessionId, AgentSessionLifecycle, AgentSessionListRequest,
    AgentSessionMode, AgentSessionModelSelectionRequest, AgentSessionPage,
    AgentSessionRuntimeSnapshot, AgentSessionTitleRenameRequest, AgentTranscriptPageRequest,
    AgentTuiPreferences, AgentTuiPreferencesPatch, ModelMetadata, SettingsWrite,
};

use super::{
    replay, AgentBridge, AgentReply, OlderTranscript, OpenedSession, ReplayedItem, TurnUpdate,
};
use crate::app_event::{AgentCommand, AppCommand, AppEvent, Op};

/// How many of a reopened session's latest transcript items are replayed,
/// and how many more each earlier page holds.
pub(super) const REPLAYED_ITEMS: usize = 200;

/// What a first message still lacks, each absence sending the person
/// somewhere else: a Provider is added in the settings center's Providers,
/// a model is chosen with `/model` (or by the model policy, which the
/// sessions created afterwards take).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct SetupNeeded {
    /// No default Provider: the Providers page is the only place to add one.
    pub(crate) provider: bool,
    /// A Provider, but no model for the first turn: `/model` chooses one.
    pub(crate) model: bool,
}

/// What the interface still needs set up before a session can run a turn.
pub(crate) fn setup_needed(
    registry: &AgentProviderRegistrySnapshot,
    model_override: bool,
) -> SetupNeeded {
    let provider = registry.default_provider_id.is_none();
    SetupNeeded {
        provider,
        // `-m` gives the session its model, so the policy's being empty
        // does not stand in the way.
        model: !provider && !model_override && registry.model_policy.model.trim().is_empty(),
    }
}

/// What the person is told when a Provider is there but no model is: the
/// two ways to choose one do different things.
pub(crate) const MODEL_NOT_CHOSEN: &str = "No model is chosen yet. Pick one with `/model`, \
 or set the model policy in the settings center.";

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
    pub(crate) advisor: Option<hanafubuki_agent::AdvisorSessionStatus>,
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
    pub(super) fn command(&mut self, command: AgentCommand) -> Option<TurnUpdate> {
        self.run_command(command)
            .unwrap_or_else(|message| Some(TurnUpdate::Error(message)))
    }

    /// Runs `command`: what it found at once, or `None` when its answer
    /// comes back as a reply.
    fn run_command(&mut self, command: AgentCommand) -> Result<Option<TurnUpdate>, String> {
        match command {
            AgentCommand::NewSession => {
                self.remember_permissions()?;
                self.pending_title = None;
                let model = self.model.clone();
                self.spawn(|agent| async move {
                    Ok(Some(AgentReply::SessionOpened(
                        no_session(&agent, model).await,
                    )))
                })
            }
            AgentCommand::Resume(session_id) => {
                self.pending_title = None;
                // The session's tools work where it worked: the working
                // directory follows the session, as Codex's resume does,
                // unless the person said otherwise. Inside a run the
                // prompt cannot take the screen: an unset setting keeps the
                // current directory, and `/cd` moves.
                let move_to = self.resume_cwd() == Some(AgentResumeCwd::Session);
                self.enter_session_workspace(session_id, move_to)?;
                let opened = self.open(session_id)?;
                return Ok(self.reply(AgentReply::SessionOpened(opened)));
            }
            AgentCommand::Compact => {
                let session = self.current()?;
                let sink = self.sink();
                self.spawn(move |agent| async move {
                    agent
                        .compact_session_with_sink(
                            session.id,
                            session.generation,
                            session.revision,
                            sink,
                        )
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
                self.spawn(move |agent| async move {
                    let session = agent
                        .set_session_model(AgentSessionModelSelectionRequest {
                            session_id: session.id,
                            generation: session.generation,
                            revision: session.revision,
                            provider_id,
                            model,
                        })
                        .await
                        .map_err(|error| format!("the model was not changed: {error}"))?;
                    Ok(Some(AgentReply::Update(Box::new(
                        TurnUpdate::ModelChanged(session.selected_model().model),
                    ))))
                })
            }
            AgentCommand::ForgetLearnedModelFacts => {
                let session = self.current()?.selected_model();
                self.spawn(move |agent| async move {
                    let forgotten = agent
                        .forget_learned_model_facts(&session.provider_id, Some(&session.model))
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
                self.spawn(|_| async move {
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
                self.spawn(move |_agent| async move {
                    let session = backend
                        .set_session_role(session, Some(role))
                        .await
                        .map_err(|error| format!("the role was not changed: {error}"))?;
                    Ok(Some(AgentReply::Update(Box::new(TurnUpdate::RoleChanged(
                        session.role,
                    )))))
                })
            }
            AgentCommand::SetMode(mode) => {
                let session = self.current()?;
                let backend = self.backend.clone();
                self.spawn(move |_agent| async move {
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
            AgentCommand::Status => {
                let session = self.current()?;
                let backend = self.backend.clone();
                self.spawn(move |_| async move {
                    // Everything `/status` reports is the driven Agent's.
                    let modes = backend.permission_modes(session.id).await?;
                    let permission_mode = match modes.permission.as_deref() {
                        Some(mode) => {
                            serde_json::from_value(serde_json::Value::String(mode.to_string()))
                                .map_err(|error| {
                                    format!("the permission mode was not read: {error}")
                                })?
                        }
                        None => backend.settings_view().await?.settings.permission_mode,
                    };
                    let registry = backend.provider_registry().await?;
                    let roots = backend
                        .workspace_roots(Some(session.id))
                        .await?
                        .into_iter()
                        .collect::<Vec<_>>();
                    // The session's own mode, else the configured one.
                    let selected = session.selected_model();
                    let metadata =
                        super::effort::selected_model_metadata(&*backend, &session).await?;
                    let provider = registry
                        .providers
                        .iter()
                        .find(|provider| provider.id == selected.provider_id)
                        .map_or_else(
                            || selected.provider_id.clone(),
                            |provider| provider.display_name.clone(),
                        );
                    let advisor = backend.advisor_status(session.id).await?;
                    Ok(Some(AgentReply::Update(Box::new(
                        TurnUpdate::StatusReport(Box::new(StatusReport {
                            advisor,
                            session,
                            provider,
                            permission_mode,
                            roots,
                            metadata,
                        })),
                    ))))
                })
            }
            AgentCommand::Context => {
                let session = self.current()?;
                self.spawn(move |agent| async move {
                    let context = agent
                        .session_context(session.id)
                        .await
                        .map_err(|error| format!("the context was not read: {error}"))?;
                    Ok(Some(AgentReply::Update(Box::new(
                        TurnUpdate::ContextReport(Box::new(context)),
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
                self.spawn(move |_agent| async move {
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
        // The picker lists the sessions of the Agent being driven: a peer's
        // session is the one a reconnecting client needs to find.
        //
        // This machine's Agent answers synchronously, and it is asked that
        // way: the caller is the app loop, and blocking it on the Agent's
        // runtime for a call that needs nothing from that runtime is what
        // made the resume picker time out under a loaded machine.
        let page = if !self.backend.is_remote() {
            self.agent
                .list_sessions_page(request)
                .map_err(|error| error.to_string())
        } else {
            let backend = self.backend.clone();
            super::workspace::block_on_backend(&self.agent, move || async move {
                backend.list_sessions(request).await
            })
        };
        page.map_err(|error| format!("the sessions were not listed: {error}"))
    }

    /// The interface's preferences (`[tui]`); the defaults when the
    /// configuration cannot be read.
    pub(crate) fn tui_preferences(&self) -> AgentTuiPreferences {
        let agent = self.agent.clone();
        self.agent
            .runtime()
            .block_on(async move { agent.tui_preferences().await })
            .ok()
            .and_then(Result::ok)
            .unwrap_or_default()
    }

    /// Saves `patch` into the interface's preferences off the loop; the
    /// preferences as the layers then resolve them come back as
    /// [`AppCommand::PreferencesSaved`] with `message`.
    pub(crate) fn save_tui_preferences(&self, patch: AgentTuiPreferencesPatch, message: String) {
        let app_event_tx = self.app_event_tx.clone();
        let agent = self.agent.clone();
        self.agent.runtime().handle().spawn(async move {
            let saved = agent.write_tui_preferences(patch.clone()).await;
            app_event_tx.send(AppEvent::Command(AppCommand::PreferencesSaved {
                patch,
                message,
                saved,
            }));
        });
    }

    /// Writes `[tui]` settings by key off the loop, each checked by its
    /// spec; `[tui]` as the layers then resolve it comes back as
    /// [`AppCommand::TuiSettingsWritten`] with `message`.
    pub(crate) fn write_tui_settings(&self, write: SettingsWrite, message: String) {
        let app_event_tx = self.app_event_tx.clone();
        let agent = self.agent.clone();
        self.agent.runtime().handle().spawn(async move {
            let (written, shadowed) = match agent.write_setting_values(write).await {
                Ok(outcome) => (agent.tui_preferences().await, !outcome.shadowed.is_empty()),
                Err(error) => (Err(error), false),
            };
            app_event_tx.send(AppEvent::Command(AppCommand::TuiSettingsWritten {
                message,
                written,
                shadowed,
            }));
        });
    }

    /// The workspace roots, the first the one relative paths are read
    /// against.
    pub(crate) fn workspace_roots(&self) -> Vec<PathBuf> {
        self.agent
            .workspace_roots()
            .map(|roots| roots.into_vec())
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
        let agent = self.agent.clone();
        let model = self.model.clone();
        self.agent
            .runtime()
            .block_on(async move { no_session(&agent, model).await })
            .map_err(|failure| failure.to_string())
    }

    /// Creates the session the interface drives, bound to the worktree
    /// `/worktree` moved into for it; `waiting` and what is asked until it
    /// exists are carried out then.
    pub(super) fn create_session(&mut self, waiting: Vec<Op>) {
        self.creating = Some(waiting);
        let agent = self.agent.clone();
        let backend = self.backend.clone();
        let model = self.model.clone();
        let role = self.role.clone();
        let title = self.pending_title.take();
        let worktree = self.pending_worktree.take();
        let sink = self.sink();
        let app_event_tx = self.app_event_tx.clone();
        self.agent.runtime().handle().spawn(async move {
            let reply = match new_session(backend.clone(), model, role).await {
                Ok(session) => {
                    if let Some(title) = title {
                        let request = AgentSessionTitleRenameRequest {
                            session_id: session.id,
                            generation: session.generation,
                            revision: session.revision,
                            title,
                        };
                        if let Err(error) = agent.rename_session(request, &*sink) {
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

    /// The working directory the session `session_id` recorded, from its
    /// summary: the primary root it was created in.
    pub(crate) fn session_cwd(&self, session_id: AgentSessionId) -> Option<String> {
        let mut request = AgentSessionListRequest {
            page_size: 100,
            lifecycle: AgentSessionLifecycle::Available,
            ..AgentSessionListRequest::default()
        };
        loop {
            let page = self.agent.list_sessions_page(request.clone()).ok()?;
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
        self.runtime
            .set_working_directory(std::path::Path::new(&cwd))
            .map(|_| true)
            .map_err(|error| format!("the working directory was not changed to {cwd}: {error}"))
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
        // The session is the driven Agent's: its transcript and the snapshot
        // that describes it are read there, so a peer's session opens the way
        // this machine's does.
        // This machine's Agent opens a session through the facade, which is
        // one call and loads it; a peer is asked to resume it, then read.
        let mut opened = if !self.backend.is_remote() {
            self.agent
                .open_session(session_id, self.page_size)
                .map_err(|error| format!("the session was not opened: {error}"))?
        } else {
            let backend = self.backend.clone();
            let page_size = self.page_size;
            let (transcript, runtime) =
                super::workspace::block_on_backend(&self.agent, move || async move {
                    // A session the Agent has not touched since it started is on
                    // disk, and reading it before it is loaded fails; this is the
                    // load. On a peer it is `session/resume`, which is also what
                    // makes the session this connection's.
                    backend.load_session(session_id, page_size).await?;
                    let page = backend
                        .transcript_page(AgentTranscriptPageRequest {
                            session_id,
                            page_size,
                            cursor: None,
                            direction: hanafubuki_agent::AgentHistorySortDirection::Descending,
                            through_revision: None,
                        })
                        .await?;
                    let runtime = backend.read_snapshot(session_id).await?;
                    Ok((page, runtime))
                })
                .map_err(|error| format!("the session was not opened: {error}"))?;
            let next_event_sequence = runtime.next_event_sequence;
            hanafubuki_agent::AgentSessionOpenResult {
                runtime,
                through_revision: transcript.through_revision,
                transcript,
                next_event_sequence,
            }
        };
        let side = opened.runtime.origin == Some(hanafubuki_agent::AgentSessionOrigin::Side);
        if side {
            keep_side_history(&mut opened.transcript, session_id);
        }
        let items = opened
            .transcript
            .items
            .into_iter()
            .map(|item| (item.item_id.value(), item.content))
            .collect();
        let work = opened.runtime.compaction.as_ref().and_then(|snapshot| {
            super::WorkSnapshot::from_event(&hanafubuki_agent::AgentEventKind::CompactionUpdated {
                compaction: snapshot.clone(),
            })
        });
        let session = OpenedSession {
            work,
            session_id: Some(session_id),
            model: opened.runtime.model.clone(),
            mode: opened.runtime.mode,
            transcript: replay::transcript(&self.agent, items),
            setup_needed: SetupNeeded::default(),
            older: opened
                .transcript
                .older_cursor
                .map(|cursor| OlderTranscript {
                    session_id,
                    cursor,
                    through_revision: opened.through_revision,
                    side,
                }),
        };
        Ok((session, opened.runtime))
    }

    /// The page of the transcript before `older`, oldest first, and where
    /// the page before it begins (`None` at the session's start).
    pub(crate) fn read_older_page(
        &self,
        older: &OlderTranscript,
    ) -> Result<(Vec<ReplayedItem>, Option<OlderTranscript>), String> {
        let mut page = self
            .agent
            .read_transcript_page(AgentTranscriptPageRequest {
                session_id: older.session_id,
                page_size: self.page_size,
                cursor: Some(older.cursor.clone()),
                direction: AgentHistorySortDirection::Descending,
                through_revision: Some(older.through_revision),
            })
            .map_err(|error| format!("earlier messages were not read: {error}"))?;
        if older.side {
            keep_side_history(&mut page, older.session_id);
        }
        let items = page
            .items
            .into_iter()
            .map(|item| (item.item_id.value(), item.content))
            .collect();
        let next = page.older_cursor.map(|cursor| OlderTranscript {
            cursor,
            ..older.clone()
        });
        Ok((replay::transcript(&self.agent, items), next))
    }

    /// The session as it is now, for a call that names its generation and
    /// revision.
    pub(super) fn current(&self) -> Result<AgentSessionRuntimeSnapshot, String> {
        let session_id = self
            .session_id
            .ok_or_else(|| "there is no session yet".to_string())?;
        // The session is the driven Agent's, so it is read where it runs. This
        // machine's Agent answers synchronously and is asked that way: the
        // caller is the app loop, and a peer is the only case that needs the
        // runtime. Blocking on it here is what left `/resume` hanging on
        // Windows, where the same call never finished.
        if !self.backend.is_remote() {
            return self
                .agent
                .snapshot(session_id)
                .map_err(|error| error.to_string());
        }
        let backend = self.backend.clone();
        super::workspace::block_on_backend(&self.agent, move || async move {
            backend.read_snapshot(session_id).await
        })
    }
}

// Side chats show their own exchange; the model also reads their inherited history.
pub(super) fn keep_side_history(
    page: &mut hanafubuki_agent::AgentTranscriptPage,
    id: AgentSessionId,
) {
    if let Some(boundary) = page
        .items
        .iter()
        .position(|item| item.source_session_id != id)
    {
        page.items.truncate(boundary);
        page.older_cursor = None;
    }
}

/// No session: its header names the model a new session gets, `-m`'s or
/// the model policy's (empty when the configuration cannot be read).
pub(super) async fn no_session(agent: &AgentHandle, model: Option<String>) -> OpenedSession {
    let registry = agent.provider_registry_snapshot().await.ok();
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
        work: None,
        session_id: None,
        model,
        mode: AgentSessionMode::Default,
        transcript: Vec::new(),
        older: None,
        setup_needed,
    }
}

/// A new session in the default mode, with `model` and `role` when they
/// are given.
async fn new_session(
    backend: std::sync::Arc<dyn super::backend::AgentBackend>,
    model: Option<String>,
    role: Option<String>,
) -> Result<AgentSessionRuntimeSnapshot, String> {
    let session = backend
        .create_session(AgentSessionMode::Default, role)
        .await
        .map_err(|error| format!("the session was not created: {error}"))?;
    match model {
        Some(model) => backend
            .set_session_model(session, model)
            .await
            .map_err(|error| format!("the model was not set: {error}")),
        _ => Ok(session),
    }
}

/// `session` switched to `model`, on its Provider.
pub(crate) async fn with_model(
    agent: &AgentHandle,
    session: AgentSessionRuntimeSnapshot,
    model: String,
) -> Result<AgentSessionRuntimeSnapshot, String> {
    agent
        .set_session_model(AgentSessionModelSelectionRequest {
            session_id: session.id,
            generation: session.generation,
            revision: session.revision,
            provider_id: session.provider_id,
            model,
        })
        .await
        .map_err(|error| format!("the model was not set: {error}"))
}
