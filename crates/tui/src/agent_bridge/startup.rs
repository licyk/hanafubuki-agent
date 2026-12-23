//! Construction of the terminal session and its connection-scoped replies.
use super::{
    approvals, backend, children, commands, permissions, status, AgentBridge, ReachedPeer,
};
use crate::app_event::AppEventSender;
use std::sync::Arc;

impl AgentBridge {
    #[cfg(test)]
    pub(crate) fn new(
        runtime: Arc<hanafubuki_agent::AgentRuntime>,
        agent: hanafubuki_agent::AgentHandle,
        model: Option<String>,
        role: Option<String>,
        app_event_tx: AppEventSender,
    ) -> Self {
        Self::with_backend(
            agent.runtime().clone(),
            model,
            role,
            app_event_tx,
            Arc::new(backend::Local::new(agent, runtime.clone())),
        )
    }

    pub(crate) fn with_backend(
        io: hanafubuki_agent_runtime::ContainedRuntime,
        model: Option<String>,
        role: Option<String>,
        app_event_tx: AppEventSender,
        backend: Arc<dyn backend::AgentBackend>,
    ) -> Self {
        Self {
            io,
            input_read: None,
            followed_inputs: Default::default(),
            last_followed_start: None,
            mention_search: Default::default(),
            local_daemon: None,
            restart_local_daemon: None,
            connection_profile: Default::default(),
            active_endpoint: None,
            launch_roots: Vec::new(),
            launch_instructions: None,
            peers: vec![ReachedPeer {
                url: None,
                backend: backend.clone(),
                session: None,
                roots: Vec::new(),
            }],
            backend: backend.clone(),
            session_id: None,
            model,
            role,
            pending_title: None,
            pending_permissions: (None, None),
            creating: None,
            setup_failed: false,
            app_event_tx: app_event_tx.for_backend(&backend),
            turn: None,
            turn_running: false,
            admitting: None,
            local_start: None,
            page_size: commands::REPLAYED_ITEMS,
            mcp_login: None,
            status: status::StatusCache::default(),
            replay: Default::default(),
            review: None,
            denials: permissions::RecentDenials::default(),
            pending_worktree: None,
            pending_remote_workspace: None,
            children: children::ChildRequests::default(),
            peer_approvals: Arc::new(approvals::PeerApprovals::default()),
            peer_questions: Arc::new(approvals::PeerQuestions::default()),
            following: None,
            waking: None,
            missed_wake: false,
            watch_only: false,
        }
    }
}

use super::{resume, settings, OpenedSession};
use crate::interface::TuiResume;
use hanafubuki_agent_session_types::{AgentSessionId, AgentSessionListRequest};
use hanafubuki_agent_settings_types::AgentTuiPreferences;
use std::path::PathBuf;

pub(crate) struct Prepared {
    pub(crate) bridge: AgentBridge,
    pub(crate) preferences: AgentTuiPreferences,
    pub(crate) launch: Vec<PathBuf>,
    pub(crate) opened: OpenedSession,
    pub(crate) resumed: Option<resume::ResumeWorkspace>,
    pub(crate) tui_state: crate::tui_state::TuiState,
    pub(crate) themes: Result<Option<crate::render::highlight::ThemeCatalog>, String>,
    pub(crate) warnings: Vec<String>,
}

impl AgentBridge {
    pub(crate) async fn prepare(
        mut self,
        entry: Option<TuiResume>,
        on_preferences: impl FnOnce(&AgentTuiPreferences, bool),
    ) -> Result<Prepared, String> {
        let backend = self.backend.clone();
        let backend = backend.as_ref();
        let tui_state = self.interface_state();
        let (send_mode, mode) = tokio::sync::oneshot::channel();
        let preferences = async {
            hanafubuki_agent_foundation::startup_timings::mark("preferences");
            let (prefs, warnings) = match backend.tui_preferences().await {
                Ok(prefs) => (prefs, Vec::new()),
                Err(error) => (AgentTuiPreferences::default(), vec![error]),
            };
            hanafubuki_agent_foundation::startup_timings::mark("preferences_ready");
            on_preferences(&prefs, warnings.is_empty());
            let _ = send_mode.send(prefs.resume_cwd);
            let themes = settings::startup_themes(backend, prefs.theme.as_deref()).await;
            (prefs, themes, warnings)
        };
        let roots = launch_roots(backend, &self.launch_roots, self.active_endpoint.is_some());
        let open = async {
            let Some(id) = resumed_session(backend, entry).await? else {
                let preview = commands::no_session(backend, self.model.clone()).await;
                return Ok::<_, String>((preview, None));
            };
            let (opened, snapshot, workspace) = resume::read(backend, id, self.page_size, async {
                mode.await.unwrap_or_default()
            })
            .await?;
            Ok((opened, Some((snapshot, workspace))))
        };
        let ((preferences, themes, warnings), launch, session) =
            tokio::join!(preferences, roots, open);
        let launch = launch.map_err(|e| format!("the working directory was not read: {e}"))?;
        if !self.launch_roots.is_empty() {
            self.launch_roots.clone_from(&launch);
            self.peers[0].roots.clone_from(&launch);
        }
        let (mut opened, resumed) = session?;
        let resumed = if let Some((snapshot, workspace)) = resumed {
            let id = snapshot.id;
            if let Err(error) = resume::apply_launch_options(
                backend,
                &mut opened,
                snapshot,
                self.launch_instructions.clone(),
                self.model.clone(),
                self.pending_permissions.0,
            )
            .await
            {
                // Some launch writes may already have committed. Show the
                // current version without replaying any write or the prompt.
                let Ok(current) = backend.read_snapshot(id).await else {
                    return Err(error);
                };
                return Err(format!(
                    "{error}. The session is now at generation {}, revision {}. No prompt was sent.",
                    current.generation.value(),
                    current.revision.value()
                ));
            }
            Some(workspace)
        } else {
            None
        };
        Ok(Prepared {
            bridge: self,
            preferences,
            launch,
            opened,
            resumed,
            tui_state,
            themes,
            warnings,
        })
    }
}

async fn launch_roots(
    backend: &dyn backend::AgentBackend,
    launch: &[PathBuf],
    on_peer: bool,
) -> Result<Vec<PathBuf>, String> {
    if launch.is_empty() {
        return backend.workspace_roots(None).await;
    }
    if !on_peer {
        return Ok(launch.to_vec());
    }
    let mut result = Vec::with_capacity(launch.len());
    for path in launch {
        result.push(backend.resolve_directory(None, path.clone()).await?.into());
    }
    Ok(result)
}

async fn resumed_session(
    backend: &dyn backend::AgentBackend,
    resume: Option<TuiResume>,
) -> Result<Option<AgentSessionId>, String> {
    match resume {
        Some(TuiResume::Session(id)) => Ok(Some(backend.display_session_id(id.value()))),
        Some(TuiResume::Last) => {
            let mut request = AgentSessionListRequest {
                with_turns: true,
                ..Default::default()
            };
            loop {
                let page = backend
                    .list_sessions(request.clone())
                    .await
                    .map_err(|error| format!("the sessions were not listed: {error}"))?;
                if let Some(session) = page.sessions.iter().find(|s| s.latest_turn_phase.is_some())
                {
                    return Ok(Some(session.session_id));
                }
                let Some(cursor) = page.next_cursor else {
                    return Ok(None);
                };
                request.cursor = Some(cursor);
            }
        }
        Some(TuiResume::Picker) | None => Ok(None),
    }
}
