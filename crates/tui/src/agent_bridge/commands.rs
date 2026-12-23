//! The slash commands that ask something of the Agent, each onto the
//! facade's calls: no session (`/new`) or a reopened one, compaction, the
//! model (and through `effort.rs` its reasoning effort) and the mode of the
//! session, and what `/status`, `/context`, `/mcp` and `/skills` report.
//! A call that waits runs on the Agent's runtime; one that does not runs
//! here.

use std::path::PathBuf;

use hanafubuki_agent_foundation::agent_settings::AgentPermissionMode;
use hanafubuki_agent_model_api::ModelMetadata;
use hanafubuki_agent_session_types::{
    AgentHistorySortDirection, AgentSessionId, AgentSessionListRequest, AgentSessionMode,
    AgentSessionPage, AgentSessionRuntimeSnapshot, AgentTranscriptPageRequest,
};

use super::{
    setup_needed, AgentBridge, AgentReply, OlderTranscript, OpenedSession, ReplayedItem, TurnUpdate,
};
use crate::app_event::{AgentCommand, AppEvent};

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

pub(super) type ThreadProgress =
    Result<Box<hanafubuki_agent_app_server_protocol::threads::ThreadView>, String>;

impl AgentBridge {
    fn inspect_thread(
        &self,
        id: uuid::Uuid,
        target: hanafubuki_agent_contracts::AgentThreadTarget,
    ) {
        let backend = self.backend.clone();
        let session = self.session_id();
        self.spawn(async move {
            let progress: ThreadProgress = async {
                let session = session.ok_or("Open a main session to view progress.")?;
                let params = hanafubuki_agent_app_server_protocol::threads::ThreadProgressParams {
                    source_thread_id: backend.thread_id(session)?,
                    target: target.reference.parse()?,
                    operation_id: target.operation_id,
                };
                backend.inspect_thread(params).await.map(Box::new)
            }
            .await;
            Ok(Some(AgentReply::Update(Box::new(
                TurnUpdate::ThreadProgress(id, progress),
            ))))
        })
    }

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
            AgentCommand::Resume(session_id) => {
                let opened = self.resume_from_chat(session_id)?;
                self.pending_title = None;
                return Ok(self.reply(AgentReply::SessionOpened(Box::new(opened))));
            }
            AgentCommand::Compact => {
                let session = self.current()?;
                let sink = self.sink();
                let backend = self.backend.clone();
                self.spawn(async move {
                    let result = backend
                        .compact(session.id, session.generation, session.revision, sink)
                        .await;
                    Ok(result.err().map(|error| {
                        AgentReply::Update(Box::new(TurnUpdate::CompactionRefused(error)))
                    }))
                });
                return Ok(Some(TurnUpdate::CompactionRequested));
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
            AgentCommand::InspectThread(id, target) => self.inspect_thread(id, target),
            AgentCommand::SetControl(mode) => return self.set_control(mode),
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

    /// `/control`: sets who may write the session, and answers with
    /// whether this connection may write it afterwards.
    fn set_control(
        &mut self,
        mode: hanafubuki_agent_app_server_protocol::payload::SessionControlMode,
    ) -> Result<Option<TurnUpdate>, String> {
        let session_id = self
            .session_id
            .ok_or_else(|| "there is no session yet".to_string())?;
        let backend = self.backend.clone();
        self.spawn(async move {
            let state = backend.set_session_control(session_id, mode).await?;
            Ok(Some(AgentReply::SessionControl {
                session_id,
                can_write: state.can_write,
            }))
        });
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
            if let Some(roots) = self.workspace_roots_override() {
                return roots;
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

    /// `session_id` with its latest transcript, for the chat to replay.
    pub(crate) fn open(&self, session_id: AgentSessionId) -> Result<OpenedSession, String> {
        self.open_with_snapshot(session_id)
            .map(|(opened, _)| opened)
    }

    pub(crate) fn display_session_id(&self, number: u64) -> AgentSessionId {
        self.backend.display_session_id(number)
    }

    pub(crate) fn server_session_id(&self, id: AgentSessionId) -> Result<AgentSessionId, String> {
        self.backend.thread_id(id).map(AgentSessionId::new)
    }

    pub(crate) fn open_with_snapshot(
        &self,
        session_id: AgentSessionId,
    ) -> Result<(OpenedSession, AgentSessionRuntimeSnapshot), String> {
        let backend = self.backend.clone();
        let page_size = self.page_size;
        super::workspace::block_on_backend(&self.io, move || async move {
            let loaded = backend.load_for_display(session_id, page_size).await?;
            super::resume::present(backend.as_ref(), loaded, page_size).await
        })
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

    /// The user prompts of the session's latest transcript page: another
    /// TUI started a turn this interface did not submit, so its message is
    /// read back from the server's history.
    pub(super) fn read_latest_prompts(&mut self, session_id: AgentSessionId) {
        let backend = self.backend.clone();
        let page_size = self.page_size;
        let request = AgentTranscriptPageRequest {
            session_id,
            page_size,
            cursor: None,
            direction: AgentHistorySortDirection::Descending,
            through_revision: None,
        };
        self.spawn(async move {
            let page = backend.presented_page(request, false).await?;
            let prompts: Vec<ReplayedItem> = page
                .items
                .into_iter()
                .filter(|item| matches!(item, ReplayedItem::User { .. }))
                .collect();
            if prompts.is_empty() {
                return Ok(None);
            }
            Ok(Some(AgentReply::Update(Box::new(TurnUpdate::UserPrompts(
                prompts,
            )))))
        });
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
        commands: Default::default(),
        consumed: None,
        replay: Default::default(),
        status: None,
        directory: None,
        running: None,
        work: None,
        target: super::InputTarget::Welcome(None),
        model,
        mode: AgentSessionMode::Default,
        transcript: Vec::new(),
        older: None,
        setup_needed,
    }
}
