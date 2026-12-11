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

use ids::Ids;
use std::sync::Arc;

use hanafubuki_agent_app_server_client::RemoteAgentService;
use hanafubuki_agent_approval::{ApprovalRequestId, ApprovalUserDecision};
use hanafubuki_agent_session_types::{
    AgentGeneration, AgentSessionId, AgentSessionMode, AgentSessionRuntimeSnapshot, AgentTurnId,
    AgentUserInputAnswer, AgentUserInputRequestId,
};
use parking_lot::Mutex;

use super::{AgentBackend, BackendFuture};
use std::future::Future;

mod files;
mod ids;
mod images;
mod pump;
pub(crate) use pump::forward;

/// A backend over a connection the host already made: it subscribes to the
/// connection's events and hands them into `events`' loop, which is what the
/// interface reads. A host that reaches the Agent another way — over the
/// app-server protocol in its own process, or a peer's — builds its
/// `RemoteAgentService`, connects it, and hands it here.
pub fn over_connection(
    service: Arc<RemoteAgentService>,
    events: &crate::TuiEvents,
    runtime: &tokio::runtime::Handle,
) -> Result<Arc<dyn AgentBackend>, String> {
    let remote = Arc::new(Remote::new(service));
    remote.start_events(events.sender(), runtime)?;
    Ok(remote)
}

/// The Agent one `remote` row reaches.
pub(crate) struct Remote {
    pub(super) service: Arc<RemoteAgentService>,
    /// This interface's id for each of the peer's.
    ids: Mutex<Ids>,
}

impl Remote {
    pub(crate) fn interactive(
        config: hanafubuki_agent_app_server_client::RemoteConfig,
        approvals: Arc<crate::agent_bridge::approvals::PeerApprovals>,
        questions: Arc<crate::agent_bridge::approvals::PeerQuestions>,
        sender: crate::app_event::AppEventSender,
    ) -> Arc<Self> {
        use crate::agent_bridge::approvals::{PeerAnswerer, PeerDecider};
        Arc::new_cyclic(|peer| {
            let events = sender.for_peer(peer.clone());
            Self::new(Arc::new(RemoteAgentService::new(
                config,
                Arc::new(PeerDecider {
                    approvals,
                    events: events.clone(),
                }),
                Arc::new(PeerAnswerer { questions, events }),
                Default::default(),
            )))
        })
    }

    pub(crate) fn start_events(
        self: &Arc<Self>,
        sender: crate::app_event::AppEventSender,
        runtime: &tokio::runtime::Handle,
    ) -> Result<(), String> {
        let events = self
            .service
            .subscribe()
            .map_err(|e| format!("the connection's events: {e}"))?;
        let _entered = runtime.enter();
        forward(events, self.clone(), sender);
        Ok(())
    }
    pub(crate) fn client(&self) -> Arc<RemoteAgentService> {
        self.service.clone()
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
            self.map_snapshot(&mut snapshot);
            Ok(snapshot)
        })
    }
}

/// The first id a remote session is given: high enough that no local
/// session, which counts from one, can be mistaken for one.
pub(crate) const REMOTE_ID_BASE: u64 = 1_000_000_000;

impl AgentBackend for Remote {
    fn maintenance(
        &self,
        action: crate::TuiMaintenanceAction,
    ) -> BackendFuture<'_, hanafubuki_agent_app_server_protocol::maintenance::MaintenanceReport>
    {
        Box::pin(async move {
            self.service
                .request(
                    hanafubuki_agent_app_server_protocol::method::METHOD_MAINTENANCE,
                    &hanafubuki_agent_app_server_protocol::maintenance::MaintenanceParams {
                        action,
                    },
                )
                .await
        })
    }

    fn stopped_reason(&self) -> Option<String> {
        self.service
            .connected()
            .is_none()
            .then(|| "the connection to the server is closed".into())
    }

    fn windows_setup(&self) -> bool {
        self.service
            .server()
            .is_some_and(|peer| peer.platform == "windows")
    }

    fn extension_catalog(
        &self,
    ) -> BackendFuture<'_, hanafubuki_agent_app_server_protocol::extensions::ActionCatalog> {
        Box::pin(self.service.extension_catalog())
    }
    fn invoke_extension(
        &self,
        request: hanafubuki_agent_app_server_protocol::extensions::InvokeExtension,
    ) -> BackendFuture<'_, hanafubuki_agent_ui_host::ExtensionReport> {
        Box::pin(self.service.invoke_extension(request))
    }
    fn is_remote(&self) -> bool {
        true
    }

    fn display_session_id(&self, number: u64) -> AgentSessionId {
        self.local_id(number)
    }

    fn thread_id(&self, session: AgentSessionId) -> Result<u64, String> {
        self.peer_of(session)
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

    fn set_instructions_file(
        &self,
        session: AgentSessionRuntimeSnapshot,
        file: String,
    ) -> BackendFuture<'_, AgentSessionRuntimeSnapshot> {
        let expected = hanafubuki_agent_app_server_protocol::payload::SessionVersion {
            generation: session.generation.value(),
            revision: session.revision.value(),
        };
        self.switched(session, move |service, id| async move {
            service
                .request(
                    hanafubuki_agent_app_server_protocol::method::METHOD_SESSION_INSTRUCTIONS,
                    &hanafubuki_agent_app_server_protocol::payload::SessionInstructionsParams {
                        session_id: id,
                        expected,
                        file,
                    },
                )
                .await
        })
    }
    fn create_session(
        &self,
        mode: AgentSessionMode,
        role: Option<String>,
        model: Option<String>,
        roots: Option<Vec<String>>,
        instructions_file: Option<String>,
    ) -> BackendFuture<'_, AgentSessionRuntimeSnapshot> {
        let mode = match mode {
            AgentSessionMode::Default => None,
            AgentSessionMode::Plan => Some("plan"),
        };
        Box::pin(async move {
            let peer = self
                .service
                .create_session_with_options(
                    hanafubuki_agent_app_server_protocol::SessionCreateParams {
                        mode: mode.map(str::to_owned),
                        role,
                        model,
                        workspace_roots: roots,
                        instructions_file,
                    },
                )
                .await?;
            // The interface reads the session it made to fill its header, so
            // the peer's summary is read back rather than guessed.
            let snapshot = self.service.snapshot(peer).await?;
            let mut snapshot: AgentSessionRuntimeSnapshot = decode(snapshot)?;
            self.map_snapshot(&mut snapshot);
            Ok(snapshot)
        })
    }

    fn plugin_status(&self) -> BackendFuture<'_, serde_json::Value> {
        let service = self.service.clone();
        Box::pin(async move { service.plugins_status().await })
    }

    fn list_skills(
        &self,
        session_id: Option<AgentSessionId>,
    ) -> BackendFuture<'_, hanafubuki_agent_skills::SkillCatalogSnapshot> {
        let peer = session_id.and_then(|session_id| self.peer_id(session_id));
        let service = self.service.clone();
        Box::pin(async move { decode(service.list_skills(peer).await?) })
    }

    fn mcp_snapshot(
        &self,
        _session_id: Option<AgentSessionId>,
    ) -> BackendFuture<'_, hanafubuki_agent_client_types::McpApplicationSnapshot> {
        let service = self.service.clone();
        Box::pin(async move { decode(service.mcp_snapshot().await?) })
    }

    fn packages(
        &self,
    ) -> BackendFuture<'_, Vec<hanafubuki_agent_client_types::AgentPackageStatus>> {
        let service = self.service.clone();
        Box::pin(async move { decode(installed(&service.packages().await?, "packages")) })
    }

    fn plugin_overview(
        &self,
    ) -> BackendFuture<'_, hanafubuki_agent_client_types::AgentPluginOverview> {
        Box::pin(async move { decode(self.service.packages().await?) })
    }

    fn transcript_page(
        &self,
        request: hanafubuki_agent_session_types::AgentTranscriptPageRequest,
    ) -> BackendFuture<'_, hanafubuki_agent_session_types::AgentTranscriptPage> {
        // The page is the peer's, asked for by the session id this interface
        // knows: the peer numbers its own sessions its own way.
        let peer = self.peer_of(request.session_id);
        Box::pin(async move {
            let mut request = serde_json::to_value(request).map_err(|error| error.to_string())?;
            request["sessionId"] = serde_json::json!(peer?);
            let page = self.service.transcript_page(request).await?;
            let mut page: hanafubuki_agent_session_types::AgentTranscriptPage = decode(page)?;
            for item in &mut page.items {
                item.source_session_id = self.local_id(item.source_session_id.value());
            }
            Ok(page)
        })
    }

    fn edit_from_turn(
        &self,
        session_id: AgentSessionId,
        turn_id: AgentTurnId,
    ) -> BackendFuture<'_, hanafubuki_agent_client_types::AgentEditFromTurn> {
        let peer = self.peer_of(session_id);
        Box::pin(async move {
            let edited = self
                .service
                .edit_from_turn(peer?, &turn_id.to_string())
                .await?;
            let mut edited: hanafubuki_agent_client_types::AgentEditFromTurn = decode(edited)?;
            self.service.drive(edited.session.id.value());
            self.map_snapshot(&mut edited.session);
            Ok(edited)
        })
    }

    fn rename_session(
        &self,
        request: hanafubuki_agent_session_types::AgentSessionTitleRenameRequest,
    ) -> BackendFuture<'_, hanafubuki_agent_session_types::AgentSessionRuntimeSnapshot> {
        Box::pin(async move {
            let mut request = request;
            request.session_id = AgentSessionId::new(self.peer_of(request.session_id)?);
            let request = serde_json::to_value(request).map_err(|error| error.to_string())?;
            let renamed = self.service.rename_session(request).await?;
            let mut snapshot: hanafubuki_agent_session_types::AgentSessionRuntimeSnapshot =
                decode(renamed)?;
            self.map_snapshot(&mut snapshot);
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

    fn worktree_create(
        &self,
        session_id: Option<AgentSessionId>,
    ) -> BackendFuture<'_, hanafubuki_agent_client_types::AgentWorktree> {
        Box::pin(async move {
            self.service
                .request(
                    hanafubuki_agent_app_server_protocol::method::METHOD_WORKTREE_CREATE,
                    &hanafubuki_agent_app_server_protocol::payload::WorktreeCreateParams {
                        source_session_id: session_id.map(|id| self.peer_of(id)).transpose()?,
                        session_id: None,
                    },
                )
                .await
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

    fn hooks_list(&self) -> BackendFuture<'_, hanafubuki_agent_client_types::AgentHooks> {
        Box::pin(async move {
            let hooks = self.service.hooks_list().await?;
            decode(hooks)
        })
    }

    fn goal(
        &self,
        session_id: AgentSessionId,
    ) -> BackendFuture<'_, Option<hanafubuki_agent_session_types::AgentGoal>> {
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
        budgets: hanafubuki_agent_client_types::AgentGoalBudgets,
    ) -> BackendFuture<'_, hanafubuki_agent_session_types::AgentGoal> {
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
    ) -> BackendFuture<'_, hanafubuki_agent_session_types::AgentGoal> {
        let peer = self.peer_of(session_id);
        Box::pin(async move {
            let goal = self.service.pause_goal(peer?).await?;
            decode(goal)
        })
    }

    fn resume_goal(
        &self,
        session_id: AgentSessionId,
    ) -> BackendFuture<'_, hanafubuki_agent_session_types::AgentGoal> {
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
        provider_id: String,
        session: AgentSessionRuntimeSnapshot,
        model: String,
    ) -> BackendFuture<'_, AgentSessionRuntimeSnapshot> {
        let expected = Some(
            hanafubuki_agent_app_server_protocol::payload::SessionVersion {
                generation: session.generation.value(),
                revision: session.revision.value(),
            },
        );
        self.switched(session, move |service, peer| async move {
            service
                .request(
                    hanafubuki_agent_app_server_protocol::method::METHOD_SESSION_SET_MODEL,
                    &hanafubuki_agent_app_server_protocol::payload::SessionSetModelParams {
                        session_id: peer,
                        provider_id,
                        model,
                        expected,
                    },
                )
                .await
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
        effort: Option<hanafubuki_agent_foundation::agent_settings::ModelReasoningEffort>,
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
    ) -> BackendFuture<'_, hanafubuki_agent_client_types::AgentBackgroundTasks> {
        let (service, peer) = (self.service.clone(), self.peer_of(root));
        Box::pin(async move {
            let mut tasks = decode(service.background_tasks(peer?).await?)?;
            self.map_task_ids(&mut tasks);
            Ok(tasks)
        })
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
        request: hanafubuki_agent_session_types::AgentSessionListRequest,
    ) -> BackendFuture<'_, hanafubuki_agent_session_types::AgentSessionPage> {
        let service = self.service.clone();
        Box::pin(async move {
            let mut page: hanafubuki_agent_session_types::AgentSessionPage = service
                .request(
                    hanafubuki_agent_app_server_protocol::method::METHOD_SESSION_LIST,
                    &self.list_params(request)?,
                )
                .await?;
            // Each summary names a session of the peer's, and the interface
            // resumes one by its own id: the ids are handed out here, so
            // picking one of the peer's sessions is something it can act on.
            for summary in &mut page.sessions {
                self.map_summary(summary);
            }
            Ok(page)
        })
    }

    fn events_since(
        &self,
        session_id: AgentSessionId,
        after: Option<hanafubuki_agent_session_types::AgentEventSequence>,
    ) -> BackendFuture<'_, hanafubuki_agent_session_types::AgentEventBatch> {
        let (service, peer) = (self.service.clone(), self.peer_of(session_id));
        Box::pin(async move {
            let after = after.map(|after| after.value());
            let mut batch: hanafubuki_agent_session_types::AgentEventBatch =
                decode(service.events(peer?, after).await?)?;
            for event in &mut batch.events {
                event.session_id = self.local_id(event.session_id.value());
            }
            Ok(batch)
        })
    }

    fn read_snapshot(
        &self,
        session_id: AgentSessionId,
    ) -> BackendFuture<'_, AgentSessionRuntimeSnapshot> {
        let (service, peer) = (self.service.clone(), self.peer_of(session_id));
        Box::pin(async move {
            let mut snapshot: AgentSessionRuntimeSnapshot = decode(service.snapshot(peer?).await?)?;
            self.map_snapshot(&mut snapshot);
            Ok(snapshot)
        })
    }

    fn model_metadata(
        &self,
        model: hanafubuki_agent_app_server_protocol::payload::ModelMetadataParams,
    ) -> BackendFuture<'_, hanafubuki_agent_model_api::ModelMetadata> {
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
        permissions: hanafubuki_agent_packages::PackagePermissions,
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
        Box::pin(async move { service.set_package_settings(&id, settings, true).await })
    }

    fn advisor_status(
        &self,
        session_id: AgentSessionId,
    ) -> BackendFuture<'_, Option<hanafubuki_agent_client_types::AdvisorSessionStatus>> {
        let (service, peer) = (self.service.clone(), self.peer_of(session_id));
        Box::pin(async move { decode(service.advisor_status(peer?).await?) })
    }

    fn advisor_stats(&self) -> BackendFuture<'_, hanafubuki_agent_client_types::AdvisorStats> {
        let service = self.service.clone();
        Box::pin(async move { decode(service.advisor_stats().await?) })
    }

    fn memory_status(&self) -> BackendFuture<'_, hanafubuki_agent_memory::AgentMemoryStatus> {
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
        mode: hanafubuki_agent_foundation::agent_settings::AgentPermissionMode,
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
        mode: hanafubuki_agent_foundation::agent_settings::AgentSandboxMode,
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

    fn provider_models(
        &self,
        provider_ids: Option<Vec<String>>,
    ) -> BackendFuture<'_, Vec<hanafubuki_agent_client_types::AgentProviderModelCatalogResult>>
    {
        Box::pin(async move {
            self.service
                .request(
                    hanafubuki_agent_app_server_protocol::method::METHOD_PROVIDERS_MODELS,
                    &hanafubuki_agent_app_server_protocol::payload::ProviderModelsParams {
                        provider_ids,
                    },
                )
                .await
        })
    }

    fn forget_model(&self, provider_id: String, model: Option<String>) -> BackendFuture<'_, usize> {
        Box::pin(async move {
            self.service
                .request(
                    hanafubuki_agent_app_server_protocol::method::METHOD_MODEL_FORGET,
                    &hanafubuki_agent_app_server_protocol::payload::ModelForgetParams {
                        provider_id,
                        model,
                    },
                )
                .await
        })
    }

    fn provider_registry(
        &self,
    ) -> BackendFuture<'_, hanafubuki_agent_settings_types::AgentProviderRegistrySettings> {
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
pub(super) fn decode<T: serde::de::DeserializeOwned>(
    value: serde_json::Value,
) -> Result<T, String> {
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
