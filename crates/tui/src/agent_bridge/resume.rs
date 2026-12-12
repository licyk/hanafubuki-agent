//! Only an activated session can supply the history page and workspace.

use super::backend::{AgentBackend, LoadedSession};
use super::workspace::block_on_backend;
use super::{AgentBridge, OlderTranscript, OpenedSession, SetupNeeded};
use hanafubuki_agent_session_types::{
    AgentHistorySortDirection, AgentSessionId, AgentSessionOrigin, AgentSessionRuntimeSnapshot,
    AgentTranscriptPageRequest,
};
use hanafubuki_agent_settings_types::AgentResumeCwd;
use std::path::PathBuf;

pub(crate) struct ResumeWorkspace {
    id: AgentSessionId,
    cwd: Option<String>,
    roots: Vec<PathBuf>,
}

pub(super) async fn present(
    backend: &dyn AgentBackend,
    loaded: LoadedSession,
    page_size: usize,
) -> Result<(OpenedSession, AgentSessionRuntimeSnapshot), String> {
    let LoadedSession {
        mut runtime,
        has_model,
    } = loaded;
    let session_id = runtime.id;
    let side = runtime.origin == Some(AgentSessionOrigin::Side);
    let first = runtime.next_event_sequence.value();
    let read = |through_revision| {
        backend.presented_page(
            AgentTranscriptPageRequest {
                session_id,
                page_size,
                cursor: None,
                direction: AgentHistorySortDirection::Descending,
                through_revision,
            },
            side,
        )
    };
    // Live revisions can be ahead of storage. Only if the page overtook
    // the snapshot do we need to reconcile the running turn with history.
    let mut page = read(None).await?;
    if page.through_revision > runtime.revision {
        runtime = backend.read_snapshot(session_id).await?;
        if page.through_revision < runtime.revision {
            page = read(None).await?;
        }
        if page.through_revision > runtime.revision {
            // Storage has now demonstrably passed this revision. Pin it so
            // another commit during the refresh cannot cause a retry loop.
            page = read(Some(runtime.revision)).await?;
        }
    }
    hanafubuki_agent_foundation::startup_timings::mark("history_page");
    let work = runtime.compaction.as_ref().and_then(|snapshot| {
        super::WorkSnapshot::from_event(
            &hanafubuki_agent_session_types::AgentEventKind::CompactionUpdated {
                compaction: snapshot.clone(),
            },
        )
    });
    super::replay::restore_latest_completion(&mut page.items, &runtime);
    if let Some(turn) = &runtime.turn {
        let owner = (session_id.value(), turn.id.value());
        for call_id in &turn.pending_shell_call_ids {
            if page.items.iter().any(|item| {
                matches!(item,
                super::ReplayedItem::UserShellCommand { call_id: id, turn: Some(origin), .. }
                    if id == call_id && *origin == owner)
            }) {
                continue;
            }
            if let Some(display) = backend
                .tool_display(session_id, Some(turn.id), call_id.clone())
                .await?
            {
                page.items.push(super::ReplayedItem::UserShellCommand {
                    turn: Some(owner),
                    call_id: call_id.clone(),
                    display,
                });
            }
        }
    }
    let commands = RunningCommands::from_snapshot(&runtime, &page.items);
    let latest =
        runtime
            .turn
            .as_ref()
            .map(|turn| hanafubuki_agent_session_types::AgentTurnAccepted {
                session_id,
                turn_id: turn.id,
                generation: turn.generation,
            });
    let session = OpenedSession {
        replay: super::replay::Replay::at(
            first,
            runtime.next_event_sequence.value(),
            &page.items,
            runtime
                .turn
                .as_ref()
                .filter(|turn| !turn.phase.is_terminal())
                .map(|turn| (session_id.value(), turn.id.value())),
        )
        .with_running(&commands),
        commands,
        status: Some(super::SessionStatus::initial(&runtime)),
        directory: None,
        consumed: latest.zip(
            runtime
                .turn
                .as_ref()
                .and_then(|turn| turn.last_consumed_steering_sequence)
                .map(|s| s.value()),
        ),
        running: latest.filter(|_| {
            runtime
                .turn
                .as_ref()
                .is_some_and(|turn| !turn.phase.is_terminal())
        }),
        work,
        target: crate::agent_bridge::InputTarget::Session(session_id),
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

pub(crate) async fn read(
    backend: &dyn AgentBackend,
    id: AgentSessionId,
    page_size: usize,
    mode: impl std::future::Future<Output = Option<AgentResumeCwd>>,
) -> Result<(OpenedSession, AgentSessionRuntimeSnapshot, ResumeWorkspace), String> {
    let loaded = backend.load_for_display(id, page_size).await?;
    let recorded = async {
        if mode.await == Some(AgentResumeCwd::Current) {
            return Ok(None);
        }
        backend.session_cwd(id).await
    };
    let ((opened, snapshot), cwd, roots) = tokio::try_join!(
        present(backend, loaded, page_size),
        recorded,
        backend.workspace_roots(Some(id)),
    )?;
    Ok((opened, snapshot, ResumeWorkspace { id, cwd, roots }))
}

impl ResumeWorkspace {
    pub(crate) fn choice(&self, launch: &[PathBuf]) -> Option<(String, String)> {
        let current = launch.first()?.to_string_lossy().into_owned();
        let saved = self.cwd.as_ref()?;
        (saved != &current).then(|| (current, saved.clone()))
    }

    pub(crate) async fn select(
        self,
        backend: &dyn AgentBackend,
        launch: Vec<PathBuf>,
        choice: AgentResumeCwd,
    ) -> Result<Vec<PathBuf>, String> {
        let mut launch = launch.into_iter();
        let current = launch.next();
        let selected = match choice {
            AgentResumeCwd::Current => current,
            AgentResumeCwd::Session => self.cwd.map(PathBuf::from),
        };
        let Some(root) = selected else {
            return Ok(self.roots);
        };
        // These names belong to the server. Never resolve a peer's paths locally.
        let same = self
            .roots
            .first()
            .is_some_and(|p| p.as_os_str() == root.as_os_str());
        let extra = launch.collect::<Vec<_>>();
        if same && (extra.is_empty() || self.roots[1..] == extra) {
            return Ok(self.roots);
        }
        backend
            .resume_workspace(self.id, root, extra)
            .await
            .map_err(|error| format!("the working directory was not changed: {error}"))
    }
}

impl AgentBridge {
    pub(super) fn resume_from_chat(&self, id: AgentSessionId) -> Result<OpenedSession, String> {
        let backend = self.backend.clone();
        let page_size = self.page_size;
        let session = self.session_id;
        let launch = if session.is_none() {
            self.workspace_roots_override()
        } else {
            None
        };
        block_on_backend(&self.io, move || async move {
            let roots = async {
                match launch {
                    Some(roots) => Ok(roots),
                    None => backend.workspace_roots(session).await,
                }
            };
            let (preferences, launch) = tokio::try_join!(backend.tui_preferences(), roots)?;
            let mode = preferences.resume_cwd.unwrap_or(AgentResumeCwd::Current);
            let (mut opened, _, workspace) = read(
                backend.as_ref(),
                id,
                page_size,
                std::future::ready(Some(mode)),
            )
            .await?;
            let chosen = workspace.select(backend.as_ref(), launch, mode).await?;
            opened.directory = chosen.first().map(|p| p.display().to_string());
            Ok(opened)
        })
    }

    pub(super) fn workspace_roots_override(&self) -> Option<Vec<PathBuf>> {
        if let Some(cwd) = &self.pending_remote_workspace {
            return Some(vec![cwd.clone()]);
        }
        (!self.launch_roots.is_empty()).then(|| self.launch_roots.clone())
    }

    pub(crate) async fn choose_workspace(
        &self,
        workspace: ResumeWorkspace,
        roots: Vec<PathBuf>,
        choice: AgentResumeCwd,
    ) -> Result<Vec<PathBuf>, String> {
        workspace.select(self.backend.as_ref(), roots, choice).await
    }
}

pub(super) async fn apply_launch_options(
    backend: &dyn AgentBackend,
    opened: &mut OpenedSession,
    mut snapshot: AgentSessionRuntimeSnapshot,
    instructions: Option<String>,
    model: Option<String>,
    permission: Option<hanafubuki_agent_foundation::agent_settings::AgentPermissionMode>,
) -> Result<(), String> {
    if let Some(file) = instructions {
        snapshot = backend.set_instructions_file(snapshot, file).await?;
    }
    if let Some(model) = model {
        snapshot = backend
            .set_session_model(snapshot.provider_id.clone(), snapshot, model)
            .await?;
        opened.model.clone_from(&snapshot.model);
        opened.setup_needed.model = opened.model.is_empty();
        opened.status = Some(super::SessionStatus::initial(&snapshot));
    }
    if let Some(mode) = permission {
        backend.set_permission_mode(snapshot.id, mode).await?;
        if let Some(status) = &mut opened.status {
            status.permission_mode = Some(mode);
        }
    }
    Ok(())
}

#[derive(Debug, Default)]
pub(crate) struct RunningCommands {
    pub(crate) standalone: bool,
    pub(crate) calls: Vec<RunningCommand>,
}

#[derive(Debug)]
pub(crate) struct RunningCommand {
    pub(crate) id: String,
    pub(crate) user: bool,
    pub(crate) subject: Option<String>,
    pub(crate) started_at: u128,
}

impl RunningCommands {
    fn from_snapshot(
        runtime: &AgentSessionRuntimeSnapshot,
        entries: &[super::ReplayedItem],
    ) -> Self {
        use hanafubuki_agent_session_types::{AgentActivityKind, AgentTurnPhase};
        let Some(turn) = runtime.turn.as_ref().filter(|t| !t.phase.is_terminal()) else {
            return Self::default();
        };
        let mut calls: Vec<_> = runtime
            .active_activities
            .iter()
            .filter(|activity| activity.kind == AgentActivityKind::ToolInvocation)
            .filter_map(|activity| {
                let user = match activity.presentation.action.as_str() {
                    "user_shell_command" => true,
                    "exec_command" => false,
                    _ => return None,
                };
                Some(RunningCommand {
                    id: activity.call_id.clone()?,
                    user,
                    subject: activity.presentation.subject.clone(),
                    started_at: activity.started_at,
                })
            })
            .collect();
        // The opening command is committed at admission. Its first tool event
        // moves the independent turn from Sampling to RunningTools.
        if let Some(id) = &turn.standalone_shell_call_id {
            if turn.phase == AgentTurnPhase::Sampling && !calls.iter().any(|c| &c.id == id) {
                let subject = entries.iter().find_map(|item| match item {
                    super::ReplayedItem::UserShellCommand {
                        call_id, display, ..
                    } if call_id == id => display.subject.clone(),
                    _ => None,
                });
                calls.insert(
                    0,
                    RunningCommand {
                        id: id.clone(),
                        user: true,
                        subject,
                        started_at: turn.created_at,
                    },
                );
            }
        }
        Self {
            standalone: turn.standalone_shell_call_id.is_some(),
            calls,
        }
    }
}
