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
        ),
        status: Some(super::SessionStatus::initial(&runtime)),
        directory: None,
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

    pub(crate) fn choose_workspace(
        &self,
        workspace: ResumeWorkspace,
        roots: Vec<PathBuf>,
        choice: AgentResumeCwd,
    ) -> Result<Vec<PathBuf>, String> {
        let backend = self.backend.clone();
        block_on_backend(&self.io, move || async move {
            workspace.select(backend.as_ref(), roots, choice).await
        })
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
