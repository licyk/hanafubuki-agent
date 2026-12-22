//! This machine's Agent, reached as it always was: every call is the
//! facade's own, with nothing between.

use std::sync::Arc;

use hanafubuki_agent::{
    AgentGeneration, AgentHandle, AgentRuntime, AgentSessionId, AgentSessionMode,
    AgentSessionRuntimeSnapshot, AgentTurnId, AgentUserInputAnswer, AgentUserInputRequestId,
    ApprovalRequestId, ApprovalUserDecision,
};

use super::{permission_result, AgentBackend, BackendFuture};

/// The Agent this process runs.
pub(crate) struct Local {
    pub(super) agent: AgentHandle,
    /// The standalone runtime, which holds the process-wide working
    /// directory: `/cd` moves it here, and a session reads it at its next
    /// turn. A peer's `/cd` moves that session instead.
    pub(super) runtime: Arc<AgentRuntime>,
}

impl Local {
    pub(crate) fn new(agent: AgentHandle, runtime: Arc<AgentRuntime>) -> Self {
        Self { agent, runtime }
    }
}

impl AgentBackend for Local {
    fn maintenance(
        &self,
        _action: crate::TuiMaintenanceAction,
    ) -> BackendFuture<'_, hanafubuki_agent_app_server_protocol::maintenance::MaintenanceReport>
    {
        Box::pin(async { Err("maintenance is managed by the embedding host".into()) })
    }

    fn stopped_reason(&self) -> Option<String> {
        use hanafubuki_agent::AgentAvailability;
        let status = self.runtime.slot().status();
        match status.availability {
            AgentAvailability::Running if status.generation == self.agent.generation() => None,
            AgentAvailability::Faulted { reason, .. } => Some(format!(
                "the Agent stopped after an internal error: {reason}"
            )),
            _ => Some("the Agent stopped".into()),
        }
    }
    fn needs_wake(&self, id: AgentSessionId) -> bool {
        self.agent
            .background_status(id)
            .is_ok_and(|s| s.wake == hanafubuki_agent::AgentWakeState::On)
    }
    fn submit_wake(
        &self,
        id: AgentSessionId,
        sink: std::sync::Arc<dyn hanafubuki_agent::AgentEventSink>,
    ) -> BackendFuture<'_, Option<hanafubuki_agent::AgentWakeTurnAccepted>> {
        Box::pin(async move { self.agent.submit_wake_turn_with_sink(id, sink).await })
    }

    fn windows_setup(&self) -> bool {
        cfg!(windows)
    }

    fn is_remote(&self) -> bool {
        false
    }

    fn label(&self) -> String {
        "local".to_string()
    }

    /// This machine's Agent is always there: a call that would reconnect has
    /// nothing to do.
    fn reconnect(&self) -> BackendFuture<'_, ()> {
        Box::pin(async move { Ok(()) })
    }

    fn set_instructions_file(
        &self,
        session: AgentSessionRuntimeSnapshot,
        file: String,
    ) -> BackendFuture<'_, AgentSessionRuntimeSnapshot> {
        Box::pin(async move {
            self.agent.set_session_instructions_file(
                session.id,
                session.generation,
                session.revision,
                &file,
            )
        })
    }
    fn create_session(
        &self,
        mode: AgentSessionMode,
        role: Option<String>,
        model: Option<String>,
        roots: Option<Vec<String>>,
        instructions_file: Option<String>,
    ) -> BackendFuture<'_, AgentSessionId> {
        Box::pin(async move {
            self.agent
                .create_session_with_options(mode, role, model, roots, instructions_file)
                .await
                .map(|session| session.id)
                .map_err(|error| error.to_string())
        })
    }

    fn set_session_model(
        &self,
        provider_id: String,
        session: AgentSessionRuntimeSnapshot,
        model: String,
    ) -> BackendFuture<'_, AgentSessionRuntimeSnapshot> {
        Box::pin(async move {
            self.agent
                .set_session_model(hanafubuki_agent::AgentSessionModelSelectionRequest {
                    session_id: session.id,
                    generation: session.generation,
                    revision: session.revision,
                    provider_id,
                    model,
                })
                .await
                .map_err(|error| error.to_string())
        })
    }

    fn set_session_mode(
        &self,
        session: AgentSessionRuntimeSnapshot,
        mode: AgentSessionMode,
    ) -> BackendFuture<'_, AgentSessionRuntimeSnapshot> {
        let result =
            self.agent
                .set_session_mode(session.id, session.generation, session.revision, mode);
        Box::pin(async move { result.map_err(|error| error.to_string()) })
    }

    fn set_session_control(
        &self,
        _session: AgentSessionId,
        _mode: hanafubuki_agent_app_server_protocol::payload::SessionControlMode,
    ) -> BackendFuture<'_, hanafubuki_agent_app_server_protocol::payload::SessionControlState> {
        // This process's own Agent has one connection: the session is shared.
        Box::pin(async {
            Ok(hanafubuki_agent_app_server_protocol::payload::SessionControlState::default())
        })
    }

    fn set_session_role(
        &self,
        session: AgentSessionRuntimeSnapshot,
        role: Option<String>,
    ) -> BackendFuture<'_, AgentSessionRuntimeSnapshot> {
        Box::pin(async move {
            self.agent
                .set_session_role(session.id, role.as_deref().unwrap_or("default"))
                .await
                .map_err(|error| error.to_string())
        })
    }

    fn set_session_effort(
        &self,
        session: AgentSessionRuntimeSnapshot,
        effort: Option<hanafubuki_agent::ModelReasoningEffort>,
    ) -> BackendFuture<'_, AgentSessionRuntimeSnapshot> {
        Box::pin(async move {
            self.agent
                .set_session_reasoning_effort(
                    hanafubuki_agent::AgentSessionReasoningEffortRequest {
                        session_id: session.id,
                        generation: session.generation,
                        revision: session.revision,
                        effort,
                    },
                )
                .await
                .map_err(|error| error.to_string())
        })
    }

    fn plugin_status(&self) -> BackendFuture<'_, serde_json::Value> {
        let statuses = self.agent.plugin_status();
        Box::pin(async move { serde_json::to_value(statuses).map_err(|error| error.to_string()) })
    }

    fn list_skills(
        &self,
        session_id: Option<AgentSessionId>,
    ) -> BackendFuture<'_, hanafubuki_agent::SkillCatalogSnapshot> {
        let catalog = match session_id {
            Some(session_id) => self.agent.list_skills_for_session(session_id),
            None => self.agent.list_skills(),
        };
        Box::pin(async move { catalog })
    }

    fn mcp_snapshot(
        &self,
        session_id: Option<AgentSessionId>,
    ) -> BackendFuture<'_, hanafubuki_agent::McpApplicationSnapshot> {
        Box::pin(async move {
            // A session's own servers are the ones this Agent serves; the
            // snapshot the page shows is the same one either way.
            let _ = session_id;
            self.agent.mcp_snapshot().await
        })
    }

    fn packages(&self) -> BackendFuture<'_, Vec<hanafubuki_agent::AgentPackageStatus>> {
        Box::pin(async move { self.agent.packages().await })
    }

    fn plugin_overview(&self) -> BackendFuture<'_, hanafubuki_agent::AgentPluginOverview> {
        Box::pin(async move { self.agent.plugin_overview().await })
    }

    fn transcript_page(
        &self,
        request: hanafubuki_agent::AgentTranscriptPageRequest,
    ) -> BackendFuture<'_, hanafubuki_agent::AgentTranscriptPage> {
        let page = self.agent.read_transcript_page(request);
        Box::pin(async move { page.map_err(|error| error.to_string()) })
    }

    fn edit_from_turn(
        &self,
        session_id: AgentSessionId,
        turn_id: AgentTurnId,
    ) -> BackendFuture<'_, hanafubuki_agent::AgentEditFromTurn> {
        let edited = self.agent.edit_from_turn(session_id, turn_id);
        Box::pin(async move { edited })
    }

    fn preview_attachment(
        &self,
        session: AgentSessionId,
        attachment: hanafubuki_agent_session_types::AgentImageAttachmentRef,
    ) -> BackendFuture<'_, String> {
        Box::pin(async move {
            self.agent
                .read_image_preview(session, attachment)
                .map(|v| v.data_url)
        })
    }

    fn rename_session(
        &self,
        request: hanafubuki_agent::AgentSessionTitleRenameRequest,
    ) -> BackendFuture<'_, hanafubuki_agent::AgentSessionRuntimeSnapshot> {
        let renamed = self
            .agent
            .rename_session(request, &super::super::events::DiscardSink);
        Box::pin(async move { renamed })
    }

    fn recent_messages(
        &self,
        maximum: usize,
        after: Option<u128>,
    ) -> BackendFuture<'_, Vec<hanafubuki_agent_session_types::AgentRecentInput>> {
        let messages = self.agent.recent_user_inputs(maximum, after);
        Box::pin(async move { messages.map_err(|error| error.to_string()) })
    }

    fn workspace_roots(
        &self,
        session_id: Option<AgentSessionId>,
    ) -> BackendFuture<'_, Vec<std::path::PathBuf>> {
        let roots = match session_id {
            Some(session_id) => self.agent.session_workspace_roots(session_id),
            None => self.agent.workspace_roots(),
        };
        Box::pin(async move { Ok(roots?.roots().to_vec()) })
    }

    fn set_working_directory(
        &self,
        session_id: AgentSessionId,
        path: std::path::PathBuf,
    ) -> BackendFuture<'_, Vec<std::path::PathBuf>> {
        // This machine's `/cd` is the process-wide one, unchanged: it moves
        // the standalone Agent's root, which every session reads at its next
        // turn. Asking for the session's roots afterwards is how the answer
        // is the same whatever the Agent did.
        let result = self.runtime.set_working_directory(&path);
        let agent = self.agent.clone();
        Box::pin(async move {
            result.map_err(|error| format!("the working directory was not changed: {error}"))?;
            agent
                .session_workspace_roots(session_id)
                .map(|roots| roots.roots().to_vec())
        })
    }

    fn worktree_create(
        &self,
        session_id: Option<AgentSessionId>,
    ) -> BackendFuture<'_, hanafubuki_agent::AgentWorktree> {
        Box::pin(async move {
            self.agent
                .worktree_create_from(session_id, None)
                .await
                .map_err(|error| error.to_string())
        })
    }

    fn worktree_bind(
        &self,
        session_id: AgentSessionId,
        path: std::path::PathBuf,
    ) -> BackendFuture<'_, ()> {
        Box::pin(async move {
            self.agent
                .worktree_bind(path, session_id)
                .await
                .map_err(|error| error.to_string())
        })
    }

    fn hooks_list(&self) -> BackendFuture<'_, hanafubuki_agent::AgentHooks> {
        Box::pin(async move {
            self.agent
                .hooks_list()
                .await
                .map_err(|error| error.to_string())
        })
    }

    fn goal(
        &self,
        session_id: AgentSessionId,
    ) -> BackendFuture<'_, Option<hanafubuki_agent::AgentGoal>> {
        Box::pin(async move {
            self.agent
                .goal(session_id)
                .await
                .map_err(|error| error.to_string())
        })
    }

    fn set_goal(
        &self,
        session_id: AgentSessionId,
        objective: String,
        budgets: hanafubuki_agent::AgentGoalBudgets,
    ) -> BackendFuture<'_, hanafubuki_agent::AgentGoal> {
        Box::pin(async move {
            self.agent
                .set_goal(session_id, objective, budgets)
                .await
                .map_err(|error| error.to_string())
        })
    }

    fn clear_goal(&self, session_id: AgentSessionId) -> BackendFuture<'_, bool> {
        Box::pin(async move {
            self.agent
                .clear_goal(session_id)
                .await
                .map_err(|error| error.to_string())
        })
    }

    fn pause_goal(
        &self,
        session_id: AgentSessionId,
    ) -> BackendFuture<'_, hanafubuki_agent::AgentGoal> {
        Box::pin(async move {
            self.agent
                .pause_goal(session_id)
                .await
                .map_err(|error| error.to_string())
        })
    }

    fn resume_goal(
        &self,
        session_id: AgentSessionId,
    ) -> BackendFuture<'_, hanafubuki_agent::AgentGoal> {
        Box::pin(async move {
            self.agent
                .resume_goal(session_id)
                .await
                .map_err(|error| error.to_string())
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
        let result = self
            .agent
            .resolve_approval(session_id, turn_id, generation, request_id, decision);
        Box::pin(async move { result.map_err(|error| error.to_string()) })
    }

    fn resolve_user_input(
        &self,
        session_id: AgentSessionId,
        turn_id: AgentTurnId,
        generation: AgentGeneration,
        request_id: AgentUserInputRequestId,
        answers: Vec<AgentUserInputAnswer>,
    ) -> BackendFuture<'_, ()> {
        let result = self
            .agent
            .resolve_user_input(session_id, turn_id, generation, request_id, answers);
        Box::pin(async move { result.map(|_| ()) })
    }

    fn provider_models(
        &self,
        provider_ids: Option<Vec<String>>,
    ) -> BackendFuture<'_, Vec<hanafubuki_agent::AgentProviderModelCatalogResult>> {
        Box::pin(async move {
            self.agent
                .list_provider_models(hanafubuki_agent::AgentProviderModelCatalogRequest {
                    provider_ids,
                })
                .await
        })
    }

    fn forget_model(&self, provider_id: String, model: Option<String>) -> BackendFuture<'_, usize> {
        Box::pin(async move {
            self.agent
                .forget_learned_model_facts(&provider_id, model.as_deref())
                .await
        })
    }

    fn provider_registry(
        &self,
    ) -> BackendFuture<'_, hanafubuki_agent::AgentProviderRegistrySnapshot> {
        Box::pin(async move {
            self.agent
                .provider_registry_snapshot()
                .await
                .map_err(|error| error.to_string())
        })
    }

    fn roles(
        &self,
    ) -> BackendFuture<'_, Vec<hanafubuki_agent_app_server_protocol::payload::RoleChoice>> {
        Box::pin(async move {
            Ok(self
                .agent
                .roles()
                .roles()
                .map(
                    |role| hanafubuki_agent_app_server_protocol::payload::RoleChoice {
                        name: role.name.clone(),
                        description: role.description.clone(),
                    },
                )
                .collect())
        })
    }

    fn model_metadata(
        &self,
        model: hanafubuki_agent_app_server_protocol::payload::ModelMetadataParams,
    ) -> BackendFuture<'_, hanafubuki_agent::ModelMetadata> {
        let agent = self.agent.clone();
        Box::pin(async move {
            match (model.session_id, model.provider_id, model.model) {
                (Some(session_id), _, _) => agent
                    .session_model_metadata(AgentSessionId::new(session_id))
                    .map_err(|error| error.to_string()),
                (None, Some(provider_id), Some(model)) => {
                    agent.model_metadata(&provider_id, &model).await
                }
                _ => Err("a model is named by a session, or by its Provider and id".to_string()),
            }
        })
    }

    fn archive_session(&self, session_id: AgentSessionId) -> BackendFuture<'_, ()> {
        let agent = self.agent.clone();
        Box::pin(async move {
            let session = agent
                .snapshot(session_id)
                .map_err(|error| error.to_string())?;
            agent
                .archive_session(session.id, session.generation, session.revision)
                .map(|_| ())
                .map_err(|error| error.to_string())
        })
    }

    fn restore_session(&self, session_id: AgentSessionId) -> BackendFuture<'_, ()> {
        let agent = self.agent.clone();
        Box::pin(async move {
            let session = agent
                .snapshot(session_id)
                .map_err(|error| error.to_string())?;
            agent
                .restore_session(session.id, session.generation, session.revision)
                .map(|_| ())
                .map_err(|error| error.to_string())
        })
    }

    fn delete_session(&self, session_id: AgentSessionId) -> BackendFuture<'_, ()> {
        let agent = self.agent.clone();
        Box::pin(async move {
            let session = agent
                .snapshot(session_id)
                .map_err(|error| error.to_string())?;
            agent
                .delete_session_confirmed(session.id, session.generation, session.revision)
                .map(|_| ())
                .map_err(|error| error.to_string())
        })
    }

    fn fork_at_head(&self, session_id: AgentSessionId) -> BackendFuture<'_, AgentSessionId> {
        let agent = self.agent.clone();
        Box::pin(async move {
            let session = agent
                .snapshot(session_id)
                .map_err(|error| error.to_string())?;
            agent
                .fork_session_at_head(hanafubuki_agent::AgentSessionHeadForkRequest {
                    source_session_id: session.id,
                    source_generation: session.generation,
                    source_revision: session.revision,
                })
                .map(|outcome| outcome.session.id)
                .map_err(|error| error.to_string())
        })
    }

    fn grant_package_permissions(
        &self,
        id: String,
        permissions: hanafubuki_agent::PackagePermissions,
    ) -> BackendFuture<'_, ()> {
        let agent = self.agent.clone();
        Box::pin(async move {
            agent
                .grant_package_permissions(&id, permissions)
                .await
                .map_err(|error| error.to_string())
        })
    }

    fn set_package_settings(
        &self,
        id: String,
        settings: serde_json::Value,
    ) -> BackendFuture<'_, ()> {
        let agent = self.agent.clone();
        Box::pin(async move {
            agent
                .set_package_settings(&id, settings)
                .await
                .map_err(|error| error.to_string())
        })
    }

    fn advisor_status(
        &self,
        session_id: AgentSessionId,
    ) -> BackendFuture<'_, Option<hanafubuki_agent::AdvisorSessionStatus>> {
        let status = self.agent.advisor_session_status(session_id);
        Box::pin(async move { Ok(status) })
    }

    fn advisor_stats(&self) -> BackendFuture<'_, hanafubuki_agent::AdvisorStats> {
        Box::pin(async move {
            self.agent
                .advisor_stats()
                .await
                .map_err(|error| error.to_string())
        })
    }

    fn background_tasks(
        &self,
        root: AgentSessionId,
    ) -> BackendFuture<'_, hanafubuki_agent::AgentBackgroundTasks> {
        let agent = self.agent.clone();
        Box::pin(async move {
            agent
                .background_tasks(root)
                .await
                .map_err(|error| error.to_string())
        })
    }

    fn list_sessions(
        &self,
        request: hanafubuki_agent::AgentSessionListRequest,
    ) -> BackendFuture<'_, hanafubuki_agent::AgentSessionPage> {
        let result = self.agent.list_sessions_page(request);
        Box::pin(async move { result.map_err(|error| error.to_string()) })
    }

    fn events_since(
        &self,
        session_id: AgentSessionId,
        after: Option<hanafubuki_agent::AgentEventSequence>,
    ) -> BackendFuture<'_, hanafubuki_agent::AgentEventBatch> {
        let result = self.agent.events_since(session_id, after);
        Box::pin(async move { result.map_err(|error| error.to_string()) })
    }

    fn read_snapshot(
        &self,
        session_id: AgentSessionId,
    ) -> BackendFuture<'_, AgentSessionRuntimeSnapshot> {
        let result = self.agent.snapshot(session_id);
        Box::pin(async move { result.map_err(|error| error.to_string()) })
    }

    fn memory_status(&self) -> BackendFuture<'_, hanafubuki_agent::AgentMemoryStatus> {
        Box::pin(async move {
            self.agent
                .memory_status()
                .map_err(|error| error.to_string())
        })
    }

    fn memory_contribution(
        &self,
        session_id: AgentSessionId,
    ) -> BackendFuture<'_, hanafubuki_agent_app_server_protocol::payload::MemoryContributionResult>
    {
        let result = self.agent.memory_session_contribution(session_id);
        Box::pin(async move {
            let (mode, revision) = result.map_err(|error| error.to_string())?;
            Ok(super::contribution_result(mode, revision))
        })
    }

    fn set_memory_contribution(
        &self,
        session_id: AgentSessionId,
        revision: u64,
        enabled: bool,
    ) -> BackendFuture<'_, hanafubuki_agent_app_server_protocol::payload::MemoryContributionResult>
    {
        let result = self
            .agent
            .set_memory_session_contribution(session_id, revision, enabled);
        Box::pin(async move {
            let (mode, revision) = result.map_err(|error| error.to_string())?;
            Ok(super::contribution_result(mode, revision))
        })
    }

    fn reset_memory(&self, generation: u64) -> BackendFuture<'_, u64> {
        let result = self.agent.reset_memory(generation);
        Box::pin(async move { result.map_err(|error| error.to_string()) })
    }

    fn set_permission_mode(
        &self,
        session_id: AgentSessionId,
        mode: hanafubuki_agent::AgentPermissionMode,
    ) -> BackendFuture<'_, ()> {
        let result = self.agent.set_session_permission_mode(session_id, mode);
        Box::pin(async move { result.map_err(|error| error.to_string()) })
    }

    fn set_sandbox_mode(
        &self,
        session_id: AgentSessionId,
        mode: hanafubuki_agent::AgentSandboxMode,
    ) -> BackendFuture<'_, ()> {
        let result = self.agent.set_session_sandbox_mode(session_id, mode);
        Box::pin(async move { result.map_err(|error| error.to_string()) })
    }

    fn permission_modes(
        &self,
        session_id: AgentSessionId,
    ) -> BackendFuture<
        '_,
        hanafubuki_agent_app_server_protocol::payload::SessionPermissionModesResult,
    > {
        Box::pin(async move {
            let read = |error: hanafubuki_agent::AgentError| error.to_string();
            let permission = self
                .agent
                .session_permission_mode(session_id)
                .map_err(read)?;
            let session_sandbox = self.agent.session_sandbox_mode(session_id).map_err(read)?;
            let settings = self
                .agent
                .settings_view()
                .await
                .map_err(|error| error.to_string())?
                .settings;
            let status = self.agent.sandbox_status().map_err(read)?;
            Ok(permission_result(
                permission,
                settings.permission_mode,
                session_sandbox,
                settings.sandbox_mode,
                status,
            ))
        })
    }

    fn approve_denial(
        &self,
        session_id: AgentSessionId,
        review_id: String,
    ) -> BackendFuture<'_, ()> {
        let result = self.agent.approve_denied_action(session_id, &review_id);
        Box::pin(async move { result.map_err(|error| error.to_string()) })
    }
}
