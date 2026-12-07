//! An Agent on another machine, driven over the app-server protocol.
//!
//! The `remote` row is this repository's client of that protocol, and this is
//! the interface's use of it: a call the interface makes on "the Agent" is a
//! method the peer serves, and the peer's `session.event` carries the very
//! `AgentEvent` a local turn produces, so it is put into the app loop the way
//! a local event is and the widget renders it without knowing the difference.
//!
//! Session ids are the peer's, renumbered into the interface's own space: the
//! interface compares ids with the ones it created, and a peer's numbering
//! has nothing to do with this machine's.

use std::collections::BTreeMap;
use std::sync::Arc;

use hanafubuki_agent::{
    AgentEvent, AgentEventSink, AgentGeneration, AgentSessionId, AgentSessionMode,
    AgentSessionRuntimeSnapshot, AgentTurnAccepted, AgentTurnId, AgentUserInputAnswer,
    AgentUserInputRequestId, ApprovalRequestId, ApprovalUserDecision, RemoteAgentService,
    RemoteEvent,
};
use parking_lot::Mutex;

use super::{AgentBackend, BackendFuture};
use std::future::Future;

/// The Agent one `remote` row reaches.
pub(crate) struct Remote {
    service: Arc<RemoteAgentService>,
    /// This interface's id for each of the peer's.
    ids: Mutex<Ids>,
}

#[derive(Default)]
struct Ids {
    /// The peer's session id, by this interface's.
    by_local: BTreeMap<u64, u64>,
    /// This interface's id, by the peer's.
    by_peer: BTreeMap<u64, u64>,
    /// The next id this interface hands out. It starts above every local
    /// session's, so the two spaces cannot meet.
    next: u64,
}

impl Remote {
    pub(crate) fn new(service: Arc<RemoteAgentService>) -> Self {
        Self {
            service,
            ids: Mutex::new(Ids {
                next: REMOTE_ID_BASE,
                ..Ids::default()
            }),
        }
    }

    /// The peer's id for `local`, once one was handed out.
    fn peer_id(&self, local: AgentSessionId) -> Option<u64> {
        self.ids.lock().by_local.get(&local.value()).copied()
    }

    /// This interface's id for `peer`, handing one out the first time.
    fn local_id(&self, peer: u64) -> AgentSessionId {
        let mut ids = self.ids.lock();
        if let Some(local) = ids.by_peer.get(&peer) {
            return AgentSessionId::new(*local);
        }
        let local = ids.next;
        ids.next += 1;
        ids.by_local.insert(local, peer);
        ids.by_peer.insert(peer, local);
        AgentSessionId::new(local)
    }

    /// Asks the peer to change the session `session` names, and answers with
    /// the session as the peer now has it, under this interface's id. The
    /// peer numbers its sessions its own way, so the id it answers with is
    /// replaced by the one the interface knows.
    fn switched<F, Fut>(
        &self,
        session: AgentSessionRuntimeSnapshot,
        call: F,
    ) -> BackendFuture<'_, AgentSessionRuntimeSnapshot>
    where
        F: FnOnce(Arc<RemoteAgentService>, u64) -> Fut + Send + 'static,
        Fut: Future<Output = Result<serde_json::Value, String>> + Send + 'static,
    {
        let peer = self.peer_id(session.id);
        let service = self.service.clone();
        Box::pin(async move {
            let peer = peer.ok_or_else(|| format!("session {} is not on the peer", session.id))?;
            let mut snapshot: AgentSessionRuntimeSnapshot =
                serde_json::from_value(call(service, peer).await?)
                    .map_err(|error| error.to_string())?;
            snapshot.id = session.id;
            Ok(snapshot)
        })
    }
}

/// The first id a remote session is given: high enough that no local
/// session, which counts from one, can be mistaken for one.
pub(crate) const REMOTE_ID_BASE: u64 = 1_000_000_000;

impl AgentBackend for Remote {
    fn is_remote(&self) -> bool {
        true
    }

    fn label(&self) -> String {
        format!("remote {}", self.service.url())
    }

    fn create_session(
        &self,
        mode: AgentSessionMode,
        role: Option<String>,
    ) -> BackendFuture<'_, AgentSessionRuntimeSnapshot> {
        let mode = match mode {
            AgentSessionMode::Default => None,
            AgentSessionMode::Plan => Some("plan"),
        };
        Box::pin(async move {
            let peer = self.service.create_session(mode, role.as_deref()).await?;
            let local = self.local_id(peer);
            // The interface reads the session it made to fill its header, so
            // the peer's summary is read back rather than guessed.
            let snapshot = self.service.snapshot(peer).await?;
            let mut snapshot: AgentSessionRuntimeSnapshot =
                serde_json::from_value(snapshot).map_err(|error| error.to_string())?;
            snapshot.id = local;
            Ok(snapshot)
        })
    }

    fn submit_turn(
        &self,
        session_id: AgentSessionId,
        input: hanafubuki_agent::AgentTurnRequest,
        _sink: Arc<dyn AgentEventSink>,
    ) -> BackendFuture<'_, AgentTurnAccepted> {
        let peer = self.peer_id(session_id);
        Box::pin(async move {
            let peer = peer.ok_or_else(|| format!("session {session_id} is not on the peer"))?;
            let receipt = self.service.prompt(peer, &input.text).await?;
            Ok(AgentTurnAccepted {
                session_id,
                turn_id: AgentTurnId::new(receipt.turn_id.parse().unwrap_or_default()),
                generation: AgentGeneration::new(receipt.generation),
            })
        })
    }

    fn steer_turn(
        &self,
        session_id: AgentSessionId,
        _turn_id: AgentTurnId,
        _generation: AgentGeneration,
        text: String,
        _images: Vec<hanafubuki_agent::DesktopAgentImageInput>,
        _sink: Arc<dyn AgentEventSink>,
    ) -> BackendFuture<'_, (u64, u64)> {
        let peer = self.peer_id(session_id);
        Box::pin(async move {
            let peer = peer.ok_or_else(|| format!("session {session_id} is not on the peer"))?;
            self.service.steer(peer, &text).await
        })
    }

    fn cancel_turn(
        &self,
        session_id: AgentSessionId,
        _turn_id: AgentTurnId,
        _generation: AgentGeneration,
    ) -> BackendFuture<'_, ()> {
        let peer = self.peer_id(session_id);
        Box::pin(async move {
            let peer = peer.ok_or_else(|| format!("session {session_id} is not on the peer"))?;
            self.service.cancel(peer).await
        })
    }

    fn plugin_status(&self) -> BackendFuture<'_, serde_json::Value> {
        Box::pin(async move { self.service.plugins_status().await })
    }

    fn list_skills(
        &self,
        session_id: Option<AgentSessionId>,
    ) -> BackendFuture<'_, hanafubuki_agent::SkillCatalogSnapshot> {
        let peer = session_id.and_then(|session_id| self.peer_id(session_id));
        Box::pin(async move {
            let catalog = self.service.list_skills(peer).await?;
            serde_json::from_value(catalog).map_err(|error| error.to_string())
        })
    }

    fn mcp_snapshot(
        &self,
        _session_id: Option<AgentSessionId>,
    ) -> BackendFuture<'_, hanafubuki_agent::McpApplicationSnapshot> {
        Box::pin(async move {
            let snapshot = self.service.mcp_snapshot().await?;
            serde_json::from_value(snapshot).map_err(|error| error.to_string())
        })
    }

    fn packages(&self) -> BackendFuture<'_, Vec<hanafubuki_agent::AgentPackageStatus>> {
        Box::pin(async move {
            let status = self.service.packages().await?;
            serde_json::from_value(
                status
                    .get("packages")
                    .cloned()
                    .unwrap_or(serde_json::Value::Array(Vec::new())),
            )
            .map_err(|error| error.to_string())
        })
    }

    fn marketplaces(&self) -> BackendFuture<'_, Vec<hanafubuki_agent::AgentMarketplace>> {
        Box::pin(async move {
            let status = self.service.packages().await?;
            serde_json::from_value(
                status
                    .get("marketplaces")
                    .cloned()
                    .unwrap_or(serde_json::Value::Array(Vec::new())),
            )
            .map_err(|error| error.to_string())
        })
    }

    fn transcript_page(
        &self,
        request: hanafubuki_agent::AgentTranscriptPageRequest,
    ) -> BackendFuture<'_, hanafubuki_agent::AgentTranscriptPage> {
        Box::pin(async move {
            let request = serde_json::to_value(request).map_err(|error| error.to_string())?;
            let page = self.service.transcript_page(request).await?;
            serde_json::from_value(page).map_err(|error| error.to_string())
        })
    }

    fn edit_from_turn(
        &self,
        session_id: AgentSessionId,
        turn_id: AgentTurnId,
    ) -> BackendFuture<'_, hanafubuki_agent::AgentEditFromTurn> {
        let peer = self.peer_id(session_id);
        Box::pin(async move {
            let peer = peer.ok_or_else(|| format!("session {session_id} is not on the peer"))?;
            let edited = self
                .service
                .edit_from_turn(peer, &turn_id.to_string())
                .await?;
            let mut edited: hanafubuki_agent::AgentEditFromTurn =
                serde_json::from_value(edited).map_err(|error| error.to_string())?;
            edited.session.id = session_id;
            Ok(edited)
        })
    }

    fn rename_session(
        &self,
        request: hanafubuki_agent::AgentSessionTitleRenameRequest,
    ) -> BackendFuture<'_, hanafubuki_agent::AgentSessionRuntimeSnapshot> {
        let local = request.session_id;
        let peer = self.peer_id(local);
        Box::pin(async move {
            let request = serde_json::to_value(request).map_err(|error| error.to_string())?;
            let renamed = self.service.rename_session(request).await?;
            let mut snapshot: hanafubuki_agent::AgentSessionRuntimeSnapshot =
                serde_json::from_value(renamed).map_err(|error| error.to_string())?;
            if peer.is_some() {
                snapshot.id = local;
            }
            Ok(snapshot)
        })
    }

    fn recent_messages(
        &self,
        maximum: usize,
        after: Option<u128>,
    ) -> BackendFuture<'_, Vec<String>> {
        Box::pin(async move {
            let messages = self.service.recent_messages(maximum, after).await?;
            serde_json::from_value(messages).map_err(|error| error.to_string())
        })
    }

    fn settings_catalog(&self) -> BackendFuture<'_, hanafubuki_agent::SettingsCatalog> {
        Box::pin(async move {
            let catalog = self.service.settings_catalog().await?;
            serde_json::from_value(catalog).map_err(|error| error.to_string())
        })
    }

    fn settings_view(&self) -> BackendFuture<'_, hanafubuki_agent::AgentSettingsView> {
        Box::pin(async move {
            let view = self.service.settings_view().await?;
            serde_json::from_value(view).map_err(|error| error.to_string())
        })
    }

    fn settings_write(
        &self,
        write: hanafubuki_agent::SettingsWrite,
    ) -> BackendFuture<'_, hanafubuki_agent::SettingsWriteOutcome> {
        Box::pin(async move {
            let write = serde_json::to_value(write).map_err(|error| error.to_string())?;
            let outcome = self.service.settings_write(write).await?;
            serde_json::from_value(outcome).map_err(|error| error.to_string())
        })
    }

    fn settings_action(
        &self,
        request: hanafubuki_agent::SettingsActionRequest,
    ) -> BackendFuture<'_, hanafubuki_agent::SettingsActionOutcome> {
        Box::pin(async move {
            let request = serde_json::to_value(request).map_err(|error| error.to_string())?;
            let outcome = self.service.settings_action(request).await?;
            serde_json::from_value(outcome).map_err(|error| error.to_string())
        })
    }

    fn workspace_roots(
        &self,
        session_id: Option<AgentSessionId>,
    ) -> BackendFuture<'_, Vec<std::path::PathBuf>> {
        let peer = session_id.and_then(|session_id| self.peer_id(session_id));
        Box::pin(async move {
            let roots = self.service.fs_roots(peer).await?;
            let roots: hanafubuki_agent_app_server_protocol::FsRootsResult =
                serde_json::from_value(roots).map_err(|error| error.to_string())?;
            Ok(roots
                .roots
                .into_iter()
                .map(std::path::PathBuf::from)
                .collect())
        })
    }

    fn read_document(
        &self,
        session_id: Option<AgentSessionId>,
        path: std::path::PathBuf,
    ) -> BackendFuture<'_, (std::path::PathBuf, Vec<u8>)> {
        let peer = session_id.and_then(|session_id| self.peer_id(session_id));
        Box::pin(async move {
            let read = self
                .service
                .fs_read(peer, &path.to_string_lossy(), None)
                .await?;
            let read: hanafubuki_agent_app_server_protocol::FsReadResult =
                serde_json::from_value(read).map_err(|error| error.to_string())?;
            let bytes = base64::Engine::decode(
                &base64::engine::general_purpose::STANDARD,
                read.bytes_base64,
            )
            .map_err(|error| format!("the document did not decode: {error}"))?;
            Ok((std::path::PathBuf::from(read.path), bytes))
        })
    }

    fn list_directory(
        &self,
        session_id: Option<AgentSessionId>,
        path: std::path::PathBuf,
    ) -> BackendFuture<'_, Vec<(std::path::PathBuf, bool)>> {
        let peer = session_id.and_then(|session_id| self.peer_id(session_id));
        Box::pin(async move {
            let listed = self.service.fs_list(peer, &path.to_string_lossy()).await?;
            let listed: hanafubuki_agent_app_server_protocol::FsListResult =
                serde_json::from_value(listed).map_err(|error| error.to_string())?;
            Ok(listed
                .entries
                .into_iter()
                .map(|entry| (std::path::PathBuf::from(entry.path), entry.directory))
                .collect())
        })
    }

    fn worktree_create(
        &self,
        session_id: Option<AgentSessionId>,
    ) -> BackendFuture<'_, hanafubuki_agent::AgentWorktree> {
        let peer = session_id.and_then(|session_id| self.peer_id(session_id));
        Box::pin(async move {
            let worktree = self.service.worktree_create(peer).await?;
            serde_json::from_value(worktree).map_err(|error| error.to_string())
        })
    }

    fn worktree_bind(
        &self,
        session_id: AgentSessionId,
        path: std::path::PathBuf,
    ) -> BackendFuture<'_, ()> {
        let peer = self.peer_id(session_id);
        Box::pin(async move {
            let peer = peer.ok_or_else(|| format!("session {session_id} is not on the peer"))?;
            self.service
                .worktree_bind(peer, &path.to_string_lossy())
                .await
        })
    }

    fn review_targets(&self) -> BackendFuture<'_, hanafubuki_agent::AgentReviewTargets> {
        Box::pin(async move {
            let targets = self.service.review_targets().await?;
            serde_json::from_value(targets).map_err(|error| error.to_string())
        })
    }

    fn hooks_list(&self) -> BackendFuture<'_, hanafubuki_agent::AgentHooks> {
        Box::pin(async move {
            let hooks = self.service.hooks_list().await?;
            serde_json::from_value(hooks).map_err(|error| error.to_string())
        })
    }

    fn goal(
        &self,
        session_id: AgentSessionId,
    ) -> BackendFuture<'_, Option<hanafubuki_agent::AgentGoal>> {
        let peer = self.peer_id(session_id);
        Box::pin(async move {
            let peer = peer.ok_or_else(|| format!("session {session_id} is not on the peer"))?;
            let goal = self.service.goal(peer).await?;
            serde_json::from_value(goal).map_err(|error| error.to_string())
        })
    }

    fn set_goal(
        &self,
        session_id: AgentSessionId,
        objective: String,
        budgets: hanafubuki_agent::AgentGoalBudgets,
    ) -> BackendFuture<'_, hanafubuki_agent::AgentGoal> {
        let peer = self.peer_id(session_id);
        Box::pin(async move {
            let peer = peer.ok_or_else(|| format!("session {session_id} is not on the peer"))?;
            let budgets = serde_json::to_value(budgets).map_err(|error| error.to_string())?;
            let goal = self.service.set_goal(peer, &objective, budgets).await?;
            serde_json::from_value(goal).map_err(|error| error.to_string())
        })
    }

    fn clear_goal(&self, session_id: AgentSessionId) -> BackendFuture<'_, bool> {
        let peer = self.peer_id(session_id);
        Box::pin(async move {
            let peer = peer.ok_or_else(|| format!("session {session_id} is not on the peer"))?;
            let had = self.service.clear_goal(peer).await?;
            serde_json::from_value(had).map_err(|error| error.to_string())
        })
    }

    fn pause_goal(
        &self,
        session_id: AgentSessionId,
    ) -> BackendFuture<'_, hanafubuki_agent::AgentGoal> {
        let peer = self.peer_id(session_id);
        Box::pin(async move {
            let peer = peer.ok_or_else(|| format!("session {session_id} is not on the peer"))?;
            let goal = self.service.pause_goal(peer).await?;
            serde_json::from_value(goal).map_err(|error| error.to_string())
        })
    }

    fn resume_goal(
        &self,
        session_id: AgentSessionId,
    ) -> BackendFuture<'_, hanafubuki_agent::AgentGoal> {
        let peer = self.peer_id(session_id);
        Box::pin(async move {
            let peer = peer.ok_or_else(|| format!("session {session_id} is not on the peer"))?;
            let goal = self.service.resume_goal(peer).await?;
            serde_json::from_value(goal).map_err(|error| error.to_string())
        })
    }

    fn resolve_approval(
        &self,
        session_id: AgentSessionId,
        turn_id: AgentTurnId,
        generation: AgentGeneration,
        request_id: ApprovalRequestId,
        decision: ApprovalUserDecision,
    ) -> BackendFuture<'_, ()> {
        let peer = self.peer_id(session_id);
        Box::pin(async move {
            let peer = peer.ok_or_else(|| format!("session {session_id} is not on the peer"))?;
            self.service
                .answer_approval(
                    peer,
                    &turn_id.to_string(),
                    generation.value(),
                    request_id.value(),
                    match decision {
                        ApprovalUserDecision::AllowOnce => {
                            hanafubuki_agent_app_server_protocol::payload::ApprovalDecision::AllowOnce
                        }
                        ApprovalUserDecision::AllowForSession => {
                            hanafubuki_agent_app_server_protocol::payload::ApprovalDecision::AllowForSession
                        }
                        ApprovalUserDecision::Deny => {
                            hanafubuki_agent_app_server_protocol::payload::ApprovalDecision::Deny
                        }
                    },
                )
                .await
        })
    }

    fn resolve_user_input(
        &self,
        session_id: AgentSessionId,
        turn_id: AgentTurnId,
        generation: AgentGeneration,
        request_id: AgentUserInputRequestId,
        answers: Vec<AgentUserInputAnswer>,
    ) -> BackendFuture<'_, ()> {
        let peer = self.peer_id(session_id);
        Box::pin(async move {
            let peer = peer.ok_or_else(|| format!("session {session_id} is not on the peer"))?;
            self.service
                .answer_question(
                    peer,
                    &turn_id.to_string(),
                    generation.value(),
                    request_id.value(),
                    serde_json::to_value(&answers).map_err(|error| error.to_string())?,
                )
                .await
        })
    }

    fn set_session_model(
        &self,
        session: AgentSessionRuntimeSnapshot,
        model: String,
    ) -> BackendFuture<'_, AgentSessionRuntimeSnapshot> {
        let provider = session.provider_id.clone();
        self.switched(session, move |service, peer| async move {
            service.set_session_model(peer, &provider, &model).await
        })
    }

    fn set_session_mode(
        &self,
        session: AgentSessionRuntimeSnapshot,
        mode: AgentSessionMode,
    ) -> BackendFuture<'_, AgentSessionRuntimeSnapshot> {
        let name = match mode {
            AgentSessionMode::Default => "default",
            AgentSessionMode::Plan => "plan",
        };
        self.switched(session, move |service, peer| async move {
            service.set_session_mode(peer, name).await
        })
    }

    fn set_session_role(
        &self,
        session: AgentSessionRuntimeSnapshot,
        role: Option<String>,
    ) -> BackendFuture<'_, AgentSessionRuntimeSnapshot> {
        let role = role.unwrap_or_else(|| "default".to_string());
        self.switched(session, move |service, peer| async move {
            service.set_session_role(peer, &role).await
        })
    }

    fn set_session_effort(
        &self,
        session: AgentSessionRuntimeSnapshot,
        effort: Option<hanafubuki_agent::ModelReasoningEffort>,
    ) -> BackendFuture<'_, AgentSessionRuntimeSnapshot> {
        let effort = effort
            .and_then(|effort| serde_json::to_value(effort).ok())
            .and_then(|value| value.as_str().map(str::to_string));
        self.switched(session, move |service, peer| async move {
            service.set_session_effort(peer, effort.as_deref()).await
        })
    }

    fn set_permission_mode(
        &self,
        session_id: AgentSessionId,
        mode: hanafubuki_agent::AgentPermissionMode,
    ) -> BackendFuture<'_, ()> {
        let peer = self.peer_id(session_id);
        Box::pin(async move {
            let peer = peer.ok_or_else(|| format!("session {session_id} is not on the peer"))?;
            self.service
                .set_session_permission_mode(peer, &name_of(mode)?)
                .await
        })
    }

    fn set_sandbox_mode(
        &self,
        session_id: AgentSessionId,
        mode: hanafubuki_agent::AgentSandboxMode,
    ) -> BackendFuture<'_, ()> {
        let peer = self.peer_id(session_id);
        Box::pin(async move {
            let peer = peer.ok_or_else(|| format!("session {session_id} is not on the peer"))?;
            self.service
                .set_session_sandbox_mode(peer, &name_of(mode)?)
                .await
        })
    }

    fn permission_modes(
        &self,
        session_id: AgentSessionId,
    ) -> BackendFuture<
        '_,
        hanafubuki_agent_app_server_protocol::payload::SessionPermissionModesResult,
    > {
        let peer = self.peer_id(session_id);
        Box::pin(async move {
            let peer = peer.ok_or_else(|| format!("session {session_id} is not on the peer"))?;
            let result = self.service.permission_modes(peer).await?;
            serde_json::from_value(result).map_err(|error| error.to_string())
        })
    }

    fn approve_denial(
        &self,
        session_id: AgentSessionId,
        review_id: String,
    ) -> BackendFuture<'_, ()> {
        let peer = self.peer_id(session_id);
        Box::pin(async move {
            let peer = peer.ok_or_else(|| format!("session {session_id} is not on the peer"))?;
            self.service.approve_denied(peer, &review_id).await
        })
    }
}

/// A mode's name, as the protocol writes it.
fn name_of<T: serde::Serialize>(mode: T) -> Result<String, String> {
    serde_json::to_value(mode)
        .ok()
        .and_then(|value| value.as_str().map(str::to_string))
        .ok_or_else(|| "the mode has no name".to_string())
}

/// Puts the peer's events into the interface's own event channel, with the
/// local id of the session each belongs to.
pub(crate) fn forward(
    mut events: tokio::sync::broadcast::Receiver<RemoteEvent>,
    ids: Arc<Remote>,
    sender: crate::app_event::AppEventSender,
) {
    tokio::spawn(async move {
        loop {
            let Ok(event) = events.recv().await else {
                continue;
            };
            let RemoteEvent::SessionEvent { session_id, event } = event else {
                continue;
            };
            let Ok(peer) = session_id.parse::<u64>() else {
                continue;
            };
            let Ok(mut event) = serde_json::from_value::<AgentEvent>(event) else {
                continue;
            };
            // The peer's id is rewritten to the one the interface knows, so
            // every comparison the widget makes holds.
            event.session_id = ids.local_id(peer);
            sender.send(crate::app_event::AppEvent::Agent(Box::new(event)));
        }
    });
}
