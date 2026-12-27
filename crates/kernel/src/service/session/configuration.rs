use super::*;

impl AgentService {
    /// Every live session's snapshot, by id, each taken once its own staged
    /// commit settled. Off the async runtime only.
    pub fn list_snapshots(&self) -> Vec<AgentSessionRuntimeSnapshot> {
        self.inner
            .sessions
            .cells()
            .into_iter()
            .filter_map(|cell| {
                let record = cell.lock_after_persistence_blocking().ok()?;
                Some(snapshot(cell.session_id(), &record))
            })
            .collect()
    }

    /// The permission mode the user chose for the session, if any. Turns
    /// take it in place of the configured one.
    pub fn session_permission_mode(
        &self,
        session_id: AgentSessionId,
    ) -> Result<Option<hanafubuki_agent_approval::AgentPermissionMode>, AgentError> {
        let cell = self.session(session_id)?;
        let record = cell.lock()?;
        Ok(record.runtime.permission_mode)
    }

    /// Persists the session's permission mode, including across recovery. A running
    /// turn keeps the mode it was admitted with; the next one takes this.
    /// Off the async runtime only.
    pub fn set_session_permission_mode(
        &self,
        session_id: AgentSessionId,
        mode: hanafubuki_agent_approval::AgentPermissionMode,
    ) -> Result<(), AgentError> {
        let cell = self.session(session_id)?;
        // After the staged commit settles, so its rollback cannot undo this.
        let mut guard = cell.lock_after_persistence_blocking()?;
        let record = &mut *guard;
        if record.runtime.permission_mode == Some(mode) {
            return Ok(());
        }
        let previous = record.rollback_state();
        record.runtime.permission_mode = Some(mode);
        let staged = StagedPersistence::commit(&cell, record, previous);
        drop(guard);
        self.persist_staged_blocking(staged)?;
        Ok(())
    }

    /// The sandbox mode the user chose for the session's commands, if any.
    pub fn session_sandbox_mode(
        &self,
        session_id: AgentSessionId,
    ) -> Result<Option<hanafubuki_agent_foundation::agent_settings::AgentSandboxMode>, AgentError>
    {
        let cell = self.session(session_id)?;
        let record = cell.lock()?;
        Ok(record.runtime.sandbox_mode)
    }

    /// Persists the session's sandbox mode, including across recovery. Off the
    /// async runtime only.
    pub fn set_session_sandbox_mode(
        &self,
        session_id: AgentSessionId,
        mode: hanafubuki_agent_foundation::agent_settings::AgentSandboxMode,
    ) -> Result<(), AgentError> {
        let cell = self.session(session_id)?;
        // After the staged commit settles, so its rollback cannot undo this.
        let mut guard = cell.lock_after_persistence_blocking()?;
        let record = &mut *guard;
        if record.runtime.sandbox_mode == Some(mode) {
            return Ok(());
        }
        let previous = record.rollback_state();
        record.runtime.sandbox_mode = Some(mode);
        let staged = StagedPersistence::commit(&cell, record, previous);
        drop(guard);
        self.persist_staged_blocking(staged)?;
        Ok(())
    }

    /// Updates the local summarizer's instructions at activation. They are
    /// configuration, so neither the revision nor the history changes.
    pub fn set_session_compaction_prompt(
        &self,
        session_id: AgentSessionId,
        prompt: Option<String>,
    ) -> Result<(), AgentError> {
        let cell = self.session(session_id)?;
        let mut record = cell.lock_after_persistence_blocking()?;
        if record.settings.compaction_prompt.as_deref() != prompt.as_deref() {
            ensure_head_fork_idle(&record)?;
            if record.settings.config.compaction_capability
                == crate::ModelCompactionCapability::LocalSummary
            {
                record.cancel_background_compaction();
            }
            record.settings.compaction_prompt = prompt.map(Arc::from);
        }
        Ok(())
    }

    /// The strategy that starts reductions of the session's context.
    pub fn session_compaction_strategy(
        &self,
        session_id: AgentSessionId,
    ) -> Result<crate::AgentCompactionStrategy, AgentError> {
        let cell = self.session(session_id)?;
        let record = cell.lock()?;
        Ok(record.settings.config.compaction_strategy)
    }

    /// Sets the strategy that starts reductions of the session's context,
    /// which the facade takes from `[compaction]` before each of the
    /// session's model operations, and returns whether it changed. An
    /// ephemeral session always compacts with `standard`. Only between
    /// operations. It is persisted with the session's configuration but is
    /// not a revision: no snapshot shows it, and a caller that read the
    /// revision before the operation's activation must not find it stale.
    /// Off the async runtime only.
    pub fn set_session_compaction_strategy(
        &self,
        session_id: AgentSessionId,
        strategy: crate::AgentCompactionStrategy,
    ) -> Result<bool, AgentError> {
        let cell = self.session(session_id)?;
        let mut guard = cell.lock_after_persistence_blocking()?;
        let record = &mut *guard;
        if record.settings.config.compaction_strategy == strategy {
            return Ok(false);
        }
        if record.lineage.ephemeral {
            return Err(AgentError::InvalidInput(
                "an ephemeral session compacts with the standard strategy".to_string(),
            ));
        }
        ensure_no_staged_commit(record)?;
        if record
            .runtime
            .turn
            .as_ref()
            .is_some_and(|turn| !turn.phase.is_terminal())
        {
            return Err(AgentError::TurnAlreadyRunning);
        }
        if has_active_operation(record) {
            return Err(AgentError::CompactionAlreadyRunning);
        }
        let previous = record.rollback_state();
        // A result made for the strategy it leaves is discarded.
        record.cancel_background_compaction();
        record.settings.config.compaction_strategy = strategy;
        // Refs are minted over the window as it is; a session coming back
        // keeps the blocks it left, which kept projecting.
        if strategy == crate::AgentCompactionStrategy::Hierarchical
            && record.runtime.compression.is_none()
        {
            record.runtime.compression = Some(Arc::new(crate::AgentCompressionState::default()));
        }
        let staged = StagedPersistence::commit(&cell, record, previous);
        drop(guard);
        self.persist_staged_blocking(staged)?;
        Ok(true)
    }

    /// Updates the threshold a compacting session compacts at; unset falls
    /// back to the built-in default when the status is calculated. Like
    /// `set_session_compaction_strategy`, not a snapshot revision. Off the
    /// async runtime only.
    pub fn set_session_auto_compact_threshold(
        &self,
        session_id: AgentSessionId,
        threshold_percent: Option<u8>,
    ) -> Result<(), AgentError> {
        let cell = self.session(session_id)?;
        let mut guard = cell.lock_after_persistence_blocking()?;
        let record = &mut *guard;
        if record.settings.config.auto_compact_threshold_percent == threshold_percent {
            return Ok(());
        }
        ensure_no_staged_commit(record)?;
        if record
            .runtime
            .turn
            .as_ref()
            .is_some_and(|turn| !turn.phase.is_terminal())
            || has_active_operation(record)
        {
            return Ok(());
        }
        let previous = record.rollback_state();
        record.cancel_background_compaction();
        record.settings.config.auto_compact_threshold_percent = threshold_percent;
        let staged = StagedPersistence::commit(&cell, record, previous);
        drop(guard);
        self.persist_staged_blocking(staged)
    }

    /// The session's capability scope.
    pub fn session_scope(
        &self,
        session_id: AgentSessionId,
    ) -> Result<crate::AgentCapabilityScope, AgentError> {
        let cell = self.session(session_id)?;
        let record = cell.lock()?;
        Ok(record.settings.config.scope.clone())
    }

    /// Gives the session the scope and instructions of another role, and
    /// returns its snapshot. Only while no turn or compaction runs, so no
    /// running step's plan changes; committed durably as a new revision.
    /// Off the async runtime only.
    pub fn set_session_role(
        &self,
        session_id: AgentSessionId,
        scope: crate::AgentCapabilityScope,
        role_instructions: Option<String>,
    ) -> Result<AgentSessionRuntimeSnapshot, AgentError> {
        self.change_session_instructions(session_id, None, move |config| {
            config.scope = scope;
            config.role_instructions = role_instructions;
        })
    }

    /// Gives the session `scope` alone: its role's instructions, model and
    /// effort stay. For a setting that narrows every role (`disabledTools`),
    /// applied to a session that holds a role as the setting changes. Only
    /// while no turn or compaction runs, as [`Self::set_session_role`].
    pub fn refresh_session_scope(
        &self,
        session_id: AgentSessionId,
        scope: crate::AgentCapabilityScope,
    ) -> Result<AgentSessionRuntimeSnapshot, AgentError> {
        self.change_session_instructions(session_id, None, move |config| {
            config.scope = scope;
        })
    }

    pub fn set_session_instructions(
        &self,
        session_id: AgentSessionId,
        generation: AgentGeneration,
        revision: AgentRevision,
        instructions: String,
    ) -> Result<AgentSessionRuntimeSnapshot, AgentError> {
        self.change_session_instructions(session_id, Some((generation, revision)), move |config| {
            config.instructions_override = Some(instructions)
        })
    }

    fn change_session_instructions(
        &self,
        session_id: AgentSessionId,
        expected: Option<(AgentGeneration, AgentRevision)>,
        change: impl FnOnce(&mut AgentSessionConfig),
    ) -> Result<AgentSessionRuntimeSnapshot, AgentError> {
        let cell = self.session(session_id)?;
        let mut guard = cell.lock_after_persistence_blocking()?;
        let record = &mut *guard;
        if let Some((generation, revision)) = expected {
            validate_session_change(record, generation, revision)?;
        }
        ensure_no_staged_commit(record)?;
        if record
            .runtime
            .turn
            .as_ref()
            .is_some_and(|turn| !turn.phase.is_terminal())
        {
            return Err(AgentError::TurnAlreadyRunning);
        }
        if has_active_operation(record) {
            return Err(AgentError::CompactionAlreadyRunning);
        }
        let mut config = record.settings.config.clone();
        change(&mut config);
        normalize_session_config(&mut config);
        validate_session_config(&config, self.inner.limits)?;
        let previous = record.rollback_state();
        record.settings.config = config;
        record.status.revision = record
            .status
            .revision
            .checked_add(1)
            .expect("agent snapshot revision exhausted");
        record.status.updated_at = now_millis();
        let staged = StagedPersistence::commit(&cell, record, previous);
        drop(guard);
        self.persist_staged_blocking(staged)?;
        self.snapshot(session_id)
    }

    pub fn set_session_turn_budget_policy(
        &self,
        session_id: AgentSessionId,
        policy: AgentTurnBudgetPolicy,
    ) -> Result<(), AgentError> {
        let policy = policy
            .validate()
            .map_err(|error| AgentError::InvalidInput(error.to_string()))?;
        let cell = self.session(session_id)?;
        let mut guard = cell.lock_after_persistence_blocking()?;
        let record = &mut *guard;
        ensure_no_staged_commit(record)?;
        if record.settings.budget_policy == policy {
            return Ok(());
        }
        if record
            .runtime
            .turn
            .as_ref()
            .is_some_and(|turn| !turn.phase.is_terminal())
        {
            return Err(AgentError::TurnAlreadyRunning);
        }
        let previous = record.rollback_state();
        record.settings.budget_policy = policy;
        record.status.revision = record
            .status
            .revision
            .checked_add(1)
            .expect("agent snapshot revision exhausted");
        record.status.updated_at = now_millis();
        let staged = StagedPersistence::commit(&cell, record, previous);
        drop(guard);
        self.persist_staged_blocking(staged)?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn set_session_model_configuration<'a>(
        &self,
        session_id: AgentSessionId,
        generation: AgentGeneration,
        revision: AgentRevision,
        protocol: ModelApiProtocol,
        address: impl Into<ModelAddress<'a>>,
        credential: Option<String>,
        headers: Vec<hanafubuki_agent_model_api::ModelHeader>,
        request_retry_policy: ModelRetryPolicy,
        update: AgentSessionModelConfigurationUpdate,
    ) -> Result<AgentSessionRuntimeSnapshot, AgentError> {
        let address = address.into();
        let base_url = address.base_url;
        let model = configured_model(
            protocol,
            self.model_endpoint(protocol, address)?,
            credential,
            headers,
            request_retry_policy,
            update.compaction_capability,
            self.model_proxy(),
        )?;
        let cell = self.session(session_id)?;
        let mut guard = cell.lock_after_persistence_blocking()?;
        let record = &mut *guard;
        validate_session_change(record, generation, revision)?;
        self.name_model_provider_at(&update.provider_id, protocol, base_url);
        // The in-flight request keeps its model and transport together.
        if record
            .runtime
            .turn
            .as_ref()
            .is_some_and(|turn| !turn.phase.is_terminal())
        {
            update
                .turn_budget
                .validate()
                .map_err(|error| AgentError::InvalidInput(error.to_string()))?;
            record.settings.pending_effort = None;
            record.settings.pending_model = Some(PendingModel {
                model,
                base_url: base_url.to_string(),
                update,
            });
            record.status.revision = record
                .status
                .revision
                .checked_add(1)
                .expect("agent snapshot revision exhausted");
            return Ok(snapshot(session_id, record));
        }
        let previous = record.rollback_state();
        self.apply_model_configuration(record, model, update)?;
        record.status.revision = record
            .status
            .revision
            .checked_add(1)
            .expect("agent snapshot revision exhausted");
        record.status.updated_at = now_millis();
        let staged = StagedPersistence::commit(&cell, record, previous);
        drop(guard);
        self.persist_staged_blocking(staged)?;
        self.snapshot(session_id)
    }

    /// Puts `update`, whose model is `model`, into `record`'s configuration,
    /// with the window the model resolves to now. The caller commits it and
    /// counts the revision.
    fn apply_model_configuration(
        &self,
        record: &mut SessionRecord,
        model: Arc<dyn ModelPort>,
        update: AgentSessionModelConfigurationUpdate,
    ) -> Result<(), AgentError> {
        let model_changed = record.settings.config.provider_id != update.provider_id
            || record.settings.config.provider_protocol != update.provider_protocol
            || record.settings.config.model != update.model
            || record
                .settings
                .model
                .route_key(&record.settings.config.model)
                .is_some_and(|route| Some(route) != model.route_key(&update.model));
        record.settings.config.provider_id = update.provider_id;
        record.settings.config.provider_protocol = update.provider_protocol;
        record.settings.config.model = update.model;
        record.settings.config.instructions = update.instructions;
        record.settings.config.reasoning_effort = update.reasoning_effort;
        let window = self.session_context_window(
            update.configured_facts.context_window_tokens,
            model.as_ref(),
            &record.settings.config.model,
        );
        record.settings.config.configured_facts = update.configured_facts;
        record.settings.config.set_context_window(window);
        record.settings.config.input_capabilities = update.input_capabilities;
        record.settings.config.auto_compaction_enabled = update.auto_compaction_enabled;
        record.settings.config.auto_compact_threshold_percent =
            update.auto_compact_threshold_percent;
        record.settings.config.compaction_capability = update.compaction_capability;
        normalize_session_config(&mut record.settings.config);
        validate_session_config(&record.settings.config, self.inner.limits)?;
        // A changed model counts its next request at its own ratio.
        if model_changed {
            record.cancel_background_compaction();
            record.settings.config.bytes_per_token_millis = None;
        }
        // Recovery refuses usage measured against another window.
        if let Some(usage) = record.runtime.usage.as_mut() {
            usage.context_window_tokens = record.settings.config.context_window_tokens;
            if model_changed {
                usage.clear_context_measurement();
            }
        }
        record.settings.effective_input_capabilities =
            self.session_input_capabilities(model.as_ref(), &record.settings.config);
        let model = self.learning_model_port(
            model,
            record.settings.config.model.clone(),
            super::model_facts::configured_facts(&record.settings.config),
        );
        record.settings.model = model;
        if model_changed {
            self.refresh_bytes_per_token(record);
        }
        record.settings.budget_policy = update
            .turn_budget
            .validate()
            .map_err(|error| AgentError::InvalidInput(error.to_string()))?;
        Ok(())
    }

    /// Installs the selection before the next step or when the turn settles.
    pub(in crate::service) fn apply_pending_changes(
        &self,
        record: &mut SessionRecord,
    ) -> Result<(), AgentError> {
        if let Some(PendingModel {
            model,
            base_url,
            update,
        }) = record.settings.pending_model.take()
        {
            self.name_model_provider_at(&update.provider_id, update.provider_protocol, &base_url);
            self.apply_model_configuration(record, model, update)?;
        }
        // After the model: a change of Provider may have taken the effort's
        // meaning with it, and this is the effort asked for last.
        if let Some(PendingEffort { effort }) = record.settings.pending_effort.take() {
            self.apply_reasoning_effort(record, effort)?;
        }
        Ok(())
    }

    pub fn set_session_reasoning_effort(
        &self,
        session_id: AgentSessionId,
        generation: AgentGeneration,
        revision: AgentRevision,
        effort: Option<hanafubuki_agent_model_api::ModelReasoningEffort>,
    ) -> Result<AgentSessionRuntimeSnapshot, AgentError> {
        let cell = self.session(session_id)?;
        let mut guard = cell.lock_after_persistence_blocking()?;
        let record = &mut *guard;
        validate_session_change(record, generation, revision)?;
        if record
            .runtime
            .turn
            .as_ref()
            .is_some_and(|turn| !turn.phase.is_terminal())
        {
            record.settings.pending_effort = Some(PendingEffort { effort });
            record.status.revision = record
                .status
                .revision
                .checked_add(1)
                .expect("agent snapshot revision exhausted");
            return Ok(snapshot(session_id, record));
        }
        let previous = record.rollback_state();
        self.apply_reasoning_effort(record, effort)?;
        record.status.revision = record
            .status
            .revision
            .checked_add(1)
            .expect("agent snapshot revision exhausted");
        record.status.updated_at = now_millis();
        let staged = StagedPersistence::commit(&cell, record, previous);
        drop(guard);
        self.persist_staged_blocking(staged)?;
        self.snapshot(session_id)
    }

    /// Puts `effort` into `record`'s configuration. The caller commits it
    /// and counts the revision.
    fn apply_reasoning_effort(
        &self,
        record: &mut SessionRecord,
        effort: Option<hanafubuki_agent_model_api::ModelReasoningEffort>,
    ) -> Result<(), AgentError> {
        record.settings.config.reasoning_effort = effort;
        // A protocol without reasoning effort ignores it, with a warning.
        normalize_session_config(&mut record.settings.config);
        validate_session_config(&record.settings.config, self.inner.limits)
    }
}
