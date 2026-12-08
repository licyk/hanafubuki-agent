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
    AgentEventSink, AgentGeneration, AgentSessionId, AgentSessionMode, AgentSessionRuntimeSnapshot,
    AgentTurnAccepted, AgentTurnId, AgentUserInputAnswer, AgentUserInputRequestId,
    ApprovalRequestId, ApprovalUserDecision, RemoteAgentService,
};
use parking_lot::Mutex;

use super::{AgentBackend, BackendFuture};
use std::future::Future;

mod files;
mod pump;
pub(crate) use pump::forward;

/// A backend over a connection the host already made: it subscribes to the
/// connection's events and hands them into `events`' loop, which is what the
/// interface reads. A host that reaches the Agent another way — over the
/// app-server protocol in its own process, or a peer's — builds its
/// `RemoteAgentService`, connects it, and hands it here.
pub fn over_connection(
    service: Arc<RemoteAgentService>,
    events: &mut crate::TuiEvents,
    runtime: &hanafubuki_agent::AgentRuntime,
) -> Result<Arc<dyn AgentBackend>, String> {
    let subscribed = service
        .subscribe()
        .map_err(|error| format!("the connection's events: {error}"))?;
    let remote = Arc::new(Remote::new(service));
    // The pump is a task; it runs on the Agent's runtime, not the caller's
    // thread, which a host calling this at startup does not have one on.
    let sender = events.sender();
    let pumping = remote.clone();
    let handle = runtime
        .slot()
        .agent()
        .map_err(|error| error.to_string())?
        .runtime()
        .handle()
        .clone();
    handle.block_on(async move {
        forward(subscribed, pumping, sender);
    });
    Ok(remote)
}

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

    /// The peer's id for the session the interface shows, which every call
    /// that names a session needs.
    fn peer_of(&self, session_id: AgentSessionId) -> Result<u64, String> {
        self.peer_id(session_id)
            .ok_or_else(|| format!("session {session_id} is not on the peer"))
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

    /// Opens the connection again, on the same service: the id mapping and
    /// the driven sessions stay, so a session the interface was showing is
    /// still the one this backend answers for after the drop.
    fn reconnect(&self) -> BackendFuture<'_, ()> {
        let service = self.service.clone();
        Box::pin(async move {
            // Taking the session back over is `load_session`'s, which the
            // bridge calls right after this: it resumes the session and reads
            // its transcript, so the interface rejoins what kept running
            // rather than replaying what it already showed.
            service.connect().await.map(|_| ())
        })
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
            let mut snapshot: AgentSessionRuntimeSnapshot = decode(snapshot)?;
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
        let peer = self.peer_of(session_id);
        Box::pin(async move {
            let receipt = self.service.prompt(peer?, &input.text).await?;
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
        let peer = self.peer_of(session_id);
        Box::pin(async move { self.service.steer(peer?, &text).await })
    }

    fn cancel_turn(
        &self,
        session_id: AgentSessionId,
        _turn_id: AgentTurnId,
        _generation: AgentGeneration,
    ) -> BackendFuture<'_, ()> {
        let peer = self.peer_of(session_id);
        Box::pin(async move { self.service.cancel(peer?).await })
    }

    fn plugin_status(&self) -> BackendFuture<'_, serde_json::Value> {
        let service = self.service.clone();
        Box::pin(async move { service.plugins_status().await })
    }

    fn list_skills(
        &self,
        session_id: Option<AgentSessionId>,
    ) -> BackendFuture<'_, hanafubuki_agent::SkillCatalogSnapshot> {
        let peer = session_id.and_then(|session_id| self.peer_id(session_id));
        let service = self.service.clone();
        Box::pin(async move { decode(service.list_skills(peer).await?) })
    }

    fn mcp_snapshot(
        &self,
        _session_id: Option<AgentSessionId>,
    ) -> BackendFuture<'_, hanafubuki_agent::McpApplicationSnapshot> {
        let service = self.service.clone();
        Box::pin(async move { decode(service.mcp_snapshot().await?) })
    }

    fn packages(&self) -> BackendFuture<'_, Vec<hanafubuki_agent::AgentPackageStatus>> {
        let service = self.service.clone();
        Box::pin(async move { decode(installed(&service.packages().await?, "packages")) })
    }

    fn marketplaces(&self) -> BackendFuture<'_, Vec<hanafubuki_agent::AgentMarketplace>> {
        let service = self.service.clone();
        Box::pin(async move { decode(installed(&service.packages().await?, "marketplaces")) })
    }

    fn transcript_page(
        &self,
        request: hanafubuki_agent::AgentTranscriptPageRequest,
    ) -> BackendFuture<'_, hanafubuki_agent::AgentTranscriptPage> {
        // The page is the peer's, asked for by the session id this interface
        // knows: the peer numbers its own sessions its own way.
        let peer = self.peer_of(request.session_id);
        Box::pin(async move {
            let mut request = serde_json::to_value(request).map_err(|error| error.to_string())?;
            request["sessionId"] = serde_json::json!(peer?);
            let page = self.service.transcript_page(request).await?;
            decode(page)
        })
    }

    fn edit_from_turn(
        &self,
        session_id: AgentSessionId,
        turn_id: AgentTurnId,
    ) -> BackendFuture<'_, hanafubuki_agent::AgentEditFromTurn> {
        let peer = self.peer_of(session_id);
        Box::pin(async move {
            let edited = self
                .service
                .edit_from_turn(peer?, &turn_id.to_string())
                .await?;
            let mut edited: hanafubuki_agent::AgentEditFromTurn = decode(edited)?;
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
            let mut snapshot: hanafubuki_agent::AgentSessionRuntimeSnapshot = decode(renamed)?;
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
            decode(messages)
        })
    }

    fn settings_catalog(&self) -> BackendFuture<'_, hanafubuki_agent::SettingsCatalog> {
        Box::pin(async move {
            let catalog = self.service.settings_catalog().await?;
            decode(catalog)
        })
    }

    fn settings_view(&self) -> BackendFuture<'_, hanafubuki_agent::AgentSettingsView> {
        Box::pin(async move {
            let view = self.service.settings_view().await?;
            decode(view)
        })
    }

    fn settings_write(
        &self,
        write: hanafubuki_agent::SettingsWrite,
    ) -> BackendFuture<'_, hanafubuki_agent::SettingsWriteOutcome> {
        Box::pin(async move {
            let write = serde_json::to_value(write).map_err(|error| error.to_string())?;
            let outcome = self.service.settings_write(write).await?;
            decode(outcome)
        })
    }

    fn settings_action(
        &self,
        request: hanafubuki_agent::SettingsActionRequest,
    ) -> BackendFuture<'_, hanafubuki_agent::SettingsActionOutcome> {
        Box::pin(async move {
            let request = serde_json::to_value(request).map_err(|error| error.to_string())?;
            let outcome = self.service.settings_action(request).await?;
            decode(outcome)
        })
    }

    fn workspace_roots(
        &self,
        session_id: Option<AgentSessionId>,
    ) -> BackendFuture<'_, Vec<std::path::PathBuf>> {
        let (service, peer) = (
            self.service.clone(),
            session_id.and_then(|id| self.peer_id(id)),
        );
        Box::pin(async move { files::roots(&service, peer).await })
    }

    fn set_working_directory(
        &self,
        session_id: AgentSessionId,
        path: std::path::PathBuf,
    ) -> BackendFuture<'_, Vec<std::path::PathBuf>> {
        let service = self.service.clone();
        let peer = self.peer_of(session_id);
        let (service, peer) = (service, peer);
        Box::pin(async move {
            let peer = peer?;
            // The peer's own session: `session/working-directory/set` moves
            // the workspace of the conversation this connection drives, on
            // the machine that runs it, and nothing of this machine's.
            service
                .set_working_directory(peer, &path.to_string_lossy())
                .await?;
            // Asked afterwards rather than assumed, so the paths the
            // interface shows are the peer's and not this machine's.
            files::roots(&service, Some(peer)).await
        })
    }

    fn read_document(
        &self,
        session_id: Option<AgentSessionId>,
        path: std::path::PathBuf,
    ) -> BackendFuture<'_, (std::path::PathBuf, Vec<u8>)> {
        let (service, peer) = (
            self.service.clone(),
            session_id.and_then(|id| self.peer_id(id)),
        );
        Box::pin(async move { files::read(&service, peer, &path).await })
    }

    fn list_directory(
        &self,
        session_id: Option<AgentSessionId>,
        path: std::path::PathBuf,
    ) -> BackendFuture<'_, Vec<(std::path::PathBuf, bool)>> {
        let (service, peer) = (
            self.service.clone(),
            session_id.and_then(|id| self.peer_id(id)),
        );
        Box::pin(async move { files::list(&service, peer, &path).await })
    }

    fn list_directories(
        &self,
        path: std::path::PathBuf,
    ) -> BackendFuture<'_, Vec<std::path::PathBuf>> {
        let service = self.service.clone();
        Box::pin(async move { files::list_directories(&service, &path).await })
    }

    fn worktree_create(
        &self,
        session_id: Option<AgentSessionId>,
    ) -> BackendFuture<'_, hanafubuki_agent::AgentWorktree> {
        let peer = session_id.and_then(|session_id| self.peer_id(session_id));
        Box::pin(async move {
            let worktree = self.service.worktree_create(peer).await?;
            decode(worktree)
        })
    }

    fn worktree_bind(
        &self,
        session_id: AgentSessionId,
        path: std::path::PathBuf,
    ) -> BackendFuture<'_, ()> {
        let peer = self.peer_of(session_id);
        Box::pin(async move {
            self.service
                .worktree_bind(peer?, &path.to_string_lossy())
                .await
        })
    }

    fn review_targets(&self) -> BackendFuture<'_, hanafubuki_agent::AgentReviewTargets> {
        Box::pin(async move {
            let targets = self.service.review_targets().await?;
            decode(targets)
        })
    }

    fn hooks_list(&self) -> BackendFuture<'_, hanafubuki_agent::AgentHooks> {
        Box::pin(async move {
            let hooks = self.service.hooks_list().await?;
            decode(hooks)
        })
    }

    fn goal(
        &self,
        session_id: AgentSessionId,
    ) -> BackendFuture<'_, Option<hanafubuki_agent::AgentGoal>> {
        let peer = self.peer_of(session_id);
        Box::pin(async move {
            let goal = self.service.goal(peer?).await?;
            decode(goal)
        })
    }

    fn set_goal(
        &self,
        session_id: AgentSessionId,
        objective: String,
        budgets: hanafubuki_agent::AgentGoalBudgets,
    ) -> BackendFuture<'_, hanafubuki_agent::AgentGoal> {
        let peer = self.peer_of(session_id);
        Box::pin(async move {
            let budgets = serde_json::to_value(budgets).map_err(|error| error.to_string())?;
            let goal = self.service.set_goal(peer?, &objective, budgets).await?;
            decode(goal)
        })
    }

    fn clear_goal(&self, session_id: AgentSessionId) -> BackendFuture<'_, bool> {
        let peer = self.peer_of(session_id);
        Box::pin(async move {
            let had = self.service.clear_goal(peer?).await?;
            decode(had)
        })
    }

    fn pause_goal(
        &self,
        session_id: AgentSessionId,
    ) -> BackendFuture<'_, hanafubuki_agent::AgentGoal> {
        let peer = self.peer_of(session_id);
        Box::pin(async move {
            let goal = self.service.pause_goal(peer?).await?;
            decode(goal)
        })
    }

    fn resume_goal(
        &self,
        session_id: AgentSessionId,
    ) -> BackendFuture<'_, hanafubuki_agent::AgentGoal> {
        let peer = self.peer_of(session_id);
        Box::pin(async move {
            let goal = self.service.resume_goal(peer?).await?;
            decode(goal)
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
        let peer = self.peer_of(session_id);
        Box::pin(async move {
            self.service
                .answer_approval(
                    peer?,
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
        let peer = self.peer_of(session_id);
        Box::pin(async move {
            self.service
                .answer_question(
                    peer?,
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

    fn background_tasks(
        &self,
        root: AgentSessionId,
    ) -> BackendFuture<'_, hanafubuki_agent::AgentBackgroundTasks> {
        let (service, peer) = (self.service.clone(), self.peer_of(root));
        Box::pin(async move { decode(service.background_tasks(peer?).await?) })
    }

    fn watch_document(
        &self,
        session_id: Option<AgentSessionId>,
        path: std::path::PathBuf,
        watch_id: String,
    ) -> BackendFuture<'_, ()> {
        let service = self.service.clone();
        let peer = session_id.and_then(|session_id| self.peer_id(session_id));
        Box::pin(async move {
            service
                .watch(peer, &path.to_string_lossy(), &watch_id)
                .await
                .map(|_| ())
        })
    }

    fn unwatch_document(&self, watch_id: String) -> BackendFuture<'_, ()> {
        let service = self.service.clone();
        Box::pin(async move { service.unwatch(&watch_id).await })
    }

    fn load_session(
        &self,
        session_id: AgentSessionId,
        _page_size: usize,
    ) -> BackendFuture<'_, bool> {
        let service = self.service.clone();
        let peer = self.peer_of(session_id);
        Box::pin(async move {
            // `session/resume` is the peer's load: it takes the session over
            // and answers with the snapshot. The events it carries are not
            // re-broadcast here — the transcript read next is the whole of
            // what the interface shows — and the watermark it leaves behind
            // is where a later reconnect resumes from.
            let answer = service.resume_from(peer?, None).await?;
            // A session recovered on the peer may have no Provider of its
            // own left and no default to fall back to. That is the same
            // state as a local one, so it reaches the interface the same
            // way: needing a model chosen.
            Ok(answer
                .get("hasModel")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(true))
        })
    }

    fn list_sessions(
        &self,
        request: hanafubuki_agent::AgentSessionListRequest,
    ) -> BackendFuture<'_, hanafubuki_agent::AgentSessionPage> {
        let service = self.service.clone();
        Box::pin(async move {
            let request = serde_json::to_value(request).map_err(|error| error.to_string())?;
            let mut page: hanafubuki_agent::AgentSessionPage =
                decode(service.list_sessions(request).await?)?;
            // Each summary names a session of the peer's, and the interface
            // resumes one by its own id: the ids are handed out here, so
            // picking one of the peer's sessions is something it can act on.
            for summary in &mut page.sessions {
                summary.session_id = self.local_id(summary.session_id.value());
            }
            Ok(page)
        })
    }

    fn events_since(
        &self,
        session_id: AgentSessionId,
        after: Option<hanafubuki_agent::AgentEventSequence>,
    ) -> BackendFuture<'_, hanafubuki_agent::AgentEventBatch> {
        let (service, peer) = (self.service.clone(), self.peer_of(session_id));
        Box::pin(async move {
            let after = after.map(|after| after.value());
            decode(service.events(peer?, after).await?)
        })
    }

    fn read_snapshot(
        &self,
        session_id: AgentSessionId,
    ) -> BackendFuture<'_, AgentSessionRuntimeSnapshot> {
        let (service, peer) = (self.service.clone(), self.peer_of(session_id));
        Box::pin(async move {
            let mut snapshot: AgentSessionRuntimeSnapshot = decode(service.snapshot(peer?).await?)?;
            snapshot.id = session_id;
            Ok(snapshot)
        })
    }

    fn model_metadata(
        &self,
        model: hanafubuki_agent_app_server_protocol::payload::ModelMetadataParams,
    ) -> BackendFuture<'_, hanafubuki_agent::ModelMetadata> {
        let service = self.service.clone();
        Box::pin(async move {
            let answer = match (model.session_id, model.provider_id, model.model) {
                (Some(session_id), _, _) => {
                    let peer = self.peer_of(AgentSessionId::new(session_id))?;
                    service.session_model_metadata(peer).await?
                }
                (None, Some(provider_id), Some(model)) => {
                    service.model_metadata(&provider_id, &model).await?
                }
                _ => return Err("a model is named by a session, or by its Provider and id".into()),
            };
            decode(answer)
        })
    }

    fn archive_session(&self, session_id: AgentSessionId) -> BackendFuture<'_, ()> {
        let (service, peer) = (self.service.clone(), self.peer_of(session_id));
        Box::pin(async move { service.archive(peer?).await })
    }

    fn restore_session(&self, session_id: AgentSessionId) -> BackendFuture<'_, ()> {
        let (service, peer) = (self.service.clone(), self.peer_of(session_id));
        Box::pin(async move { service.restore(peer?).await })
    }

    fn delete_session(&self, session_id: AgentSessionId) -> BackendFuture<'_, ()> {
        let (service, peer) = (self.service.clone(), self.peer_of(session_id));
        Box::pin(async move { service.delete(peer?).await })
    }

    fn fork_at_head(&self, session_id: AgentSessionId) -> BackendFuture<'_, AgentSessionId> {
        let (service, peer) = (self.service.clone(), self.peer_of(session_id));
        Box::pin(async move {
            let answer = service.fork(peer?, None).await?;
            let fork: serde_json::Value = decode(answer)?;
            let id = fork
                .get("sessionId")
                .and_then(|id| id.as_u64())
                .ok_or_else(|| "the peer forked without naming the fork".to_string())?;
            Ok(self.local_id(id))
        })
    }

    fn grant_package_permissions(
        &self,
        id: String,
        permissions: hanafubuki_agent::PackagePermissions,
    ) -> BackendFuture<'_, ()> {
        let service = self.service.clone();
        Box::pin(async move {
            let permissions =
                serde_json::to_value(permissions).map_err(|error| error.to_string())?;
            service.grant_package_permissions(&id, permissions).await
        })
    }

    fn set_package_settings(
        &self,
        id: String,
        settings: serde_json::Value,
    ) -> BackendFuture<'_, ()> {
        let service = self.service.clone();
        Box::pin(async move { service.set_package_settings(&id, settings).await })
    }

    fn start_review(
        &self,
        session_id: AgentSessionId,
        target: hanafubuki_agent::AgentReviewTarget,
    ) -> BackendFuture<'_, super::ReviewRun> {
        let (service, peer) = (self.service.clone(), self.peer_of(session_id));
        Box::pin(async move {
            let target = serde_json::to_value(target).map_err(|error| error.to_string())?;
            let output = service.review_start(peer?, target).await?;
            Ok(super::ReviewRun::Finished(Box::new(decode(output)?)))
        })
    }

    fn advisor_status(
        &self,
        session_id: AgentSessionId,
    ) -> BackendFuture<'_, Option<hanafubuki_agent::AdvisorSessionStatus>> {
        let (service, peer) = (self.service.clone(), self.peer_of(session_id));
        Box::pin(async move { decode(service.advisor_status(peer?).await?) })
    }

    fn advisor_stats(&self) -> BackendFuture<'_, hanafubuki_agent::AdvisorStats> {
        let service = self.service.clone();
        Box::pin(async move { decode(service.advisor_stats().await?) })
    }

    fn memory_status(&self) -> BackendFuture<'_, hanafubuki_agent::AgentMemoryStatus> {
        let service = self.service.clone();
        Box::pin(async move { decode(service.memory_status().await?) })
    }

    fn memory_contribution(
        &self,
        session_id: AgentSessionId,
    ) -> BackendFuture<'_, hanafubuki_agent_app_server_protocol::payload::MemoryContributionResult>
    {
        let (service, peer) = (self.service.clone(), self.peer_of(session_id));
        Box::pin(async move { decode(service.memory_contribution(peer?).await?) })
    }

    fn set_memory_contribution(
        &self,
        session_id: AgentSessionId,
        revision: u64,
        enabled: bool,
    ) -> BackendFuture<'_, hanafubuki_agent_app_server_protocol::payload::MemoryContributionResult>
    {
        let (service, peer) = (self.service.clone(), self.peer_of(session_id));
        Box::pin(async move {
            decode(
                service
                    .set_memory_contribution(peer?, revision, enabled)
                    .await?,
            )
        })
    }

    fn reset_memory(&self, generation: u64) -> BackendFuture<'_, u64> {
        let service = self.service.clone();
        Box::pin(async move {
            let answer: hanafubuki_agent_app_server_protocol::payload::MemoryResetResult =
                decode(service.reset_memory(generation).await?)?;
            Ok(answer.generation)
        })
    }

    fn set_permission_mode(
        &self,
        session_id: AgentSessionId,
        mode: hanafubuki_agent::AgentPermissionMode,
    ) -> BackendFuture<'_, ()> {
        let (service, peer) = (self.service.clone(), self.peer_of(session_id));
        Box::pin(async move {
            service
                .set_session_permission_mode(peer?, &name_of(mode)?)
                .await
        })
    }

    fn set_sandbox_mode(
        &self,
        session_id: AgentSessionId,
        mode: hanafubuki_agent::AgentSandboxMode,
    ) -> BackendFuture<'_, ()> {
        let (service, peer) = (self.service.clone(), self.peer_of(session_id));
        Box::pin(async move {
            service
                .set_session_sandbox_mode(peer?, &name_of(mode)?)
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
        let peer = self.peer_of(session_id);
        Box::pin(async move {
            let result = self.service.permission_modes(peer?).await?;
            decode(result)
        })
    }

    fn provider_registry(
        &self,
    ) -> BackendFuture<'_, hanafubuki_agent::AgentProviderRegistrySnapshot> {
        let service = self.service.clone();
        Box::pin(async move {
            let registry = service.providers_registry().await?;
            decode(registry)
        })
    }

    fn roles(
        &self,
    ) -> BackendFuture<'_, Vec<hanafubuki_agent_app_server_protocol::payload::RoleChoice>> {
        let service = self.service.clone();
        Box::pin(async move {
            let roles = service.roles().await?;
            decode(roles)
        })
    }

    fn approve_denial(
        &self,
        session_id: AgentSessionId,
        review_id: String,
    ) -> BackendFuture<'_, ()> {
        let peer = self.peer_of(session_id);
        Box::pin(async move { self.service.approve_denied(peer?, &review_id).await })
    }
}

/// A peer's answer, decoded into the type the interface names.
fn decode<T: serde::de::DeserializeOwned>(value: serde_json::Value) -> Result<T, String> {
    serde_json::from_value(value).map_err(|error| error.to_string())
}

/// One table of the packages answer; a peer that omits it lists none.
fn installed(value: &serde_json::Value, table: &str) -> serde_json::Value {
    value
        .get(table)
        .cloned()
        .unwrap_or(serde_json::Value::Array(Vec::new()))
}

/// A mode's name, as the protocol writes it.
fn name_of<T: serde::Serialize>(mode: T) -> Result<String, String> {
    serde_json::to_value(mode)
        .ok()
        .and_then(|value| value.as_str().map(str::to_string))
        .ok_or_else(|| "the mode has no name".to_string())
}
