use super::*;

impl AgentService {
    /// Checks what a session persisted before it is loaded: its counters,
    /// configuration, model context, message ids, usage, compaction, context
    /// window and activities. `contents` is `model_context`'s items.
    ///
    /// The configuration is re-normalized first: a rule that tightened since
    /// the session was written clamps or drops that field instead of
    /// quarantining the session; the next commit persists the repair. The
    /// integrity checks stay strict.
    pub(super) fn validate_persisted_session(
        &self,
        runtime: &mut PersistedAgentRuntimeState,
        model_context: &[AgentHistoryItem],
        contents: &[ConversationItem],
    ) -> Result<(), AgentError> {
        validate_persisted_counters(runtime, model_context)?;
        runtime.config.adopt_configured_window();
        normalize_session_config(&mut runtime.config);
        validate_session_config(&runtime.config, self.inner.limits)?;
        validate_persisted_history(contents, &runtime.config, self.inner.limits)?;
        validate_persisted_message_state(runtime, model_context, &self.inner.history_store)?;
        validate_persisted_usage(runtime.usage, &runtime.config)?;
        validate_persisted_compaction(runtime.compaction.as_ref(), runtime.revision)?;
        let mut revision = runtime.revision;
        if let (Some(base), AgentModelContextBoundary::Compacted { checkpoint }) =
            (runtime.history_base, &runtime.model_context_boundary)
        {
            if runtime.compaction.is_none()
                || checkpoint.snapshot.source_revision.value() > revision.value()
            {
                revision = self
                    .inner
                    .history_store
                    .fork_checkpoint_revision(runtime.id, base, &runtime.model_context_boundary)
                    .map_err(history_store_error)?
                    .ok_or_else(|| {
                        AgentError::Persistence(
                            "the inherited compaction checkpoint does not match its fork base"
                                .into(),
                        )
                    })?;
            }
        }
        validate_context_window_checkpoint(
            runtime.context_window,
            runtime.compaction.as_ref(),
            &runtime.model_context_boundary,
            revision,
            self.inner.limits,
        )?;
        validate_persisted_activities(&runtime.activities)
    }

    /// The live record of a validated persisted session over `model`.
    ///
    /// Nothing is running yet: cancellation tokens and the turn's model
    /// session are new, the event journal is empty, and runtime-only turn
    /// state (review denials, Skill catalog) starts over.
    pub(super) fn persisted_record(
        &self,
        runtime: PersistedAgentRuntimeState,
        model_context: Vec<AgentHistoryItem>,
        contents: &[ConversationItem],
        model: Arc<dyn ModelPort>,
    ) -> SessionRecord {
        let history_bytes = contents.iter().fold(0usize, |total, item| {
            total.saturating_add(item.retained_bytes())
        });
        let effective_input_capabilities =
            self.session_input_capabilities(model.as_ref(), &runtime.config);
        let model = self.learning_model_port(
            model,
            runtime.config.model.clone(),
            super::model_facts::configured_facts(&runtime.config),
        );
        // A turn is never resumed after a restart (it is ended as
        // interrupted), so what it ran is not kept.
        let turn = runtime.turn.map(|turn| TurnRecord {
            shell_commands: Default::default(),
            kind: TurnKind::Regular,
            id: turn.id,
            generation: turn.generation,
            phase: turn.phase,
            sampling_step: turn.sampling_step,
            reasoning: turn.reasoning,
            final_answer_message_id: turn.final_answer_message_id,
            last_error: turn.last_error,
            terminal_reason: turn.terminal_reason,
            cancellation: CancellationToken::default(),
            created_at: turn.created_at,
            updated_at: turn.updated_at,
            recovery: turn.recovery,
            budget_ledger: turn.budget_ledger,
            no_progress: turn.no_progress,
            pending_steering: turn.pending_steering.into(),
            next_steering_sequence: turn.next_steering_sequence,
            last_consumed_steering_sequence: turn.last_consumed_steering_sequence,
            model_session: model.create_model_session(),
            model_session_generation: turn.model_session_generation,
            permission_mode: turn.permission_mode,
            consecutive_auto_review_denials: 0,
            sampling_retry_policy: AgentSamplingRetryPolicy::default(),
            extensions: hanafubuki_agent_contracts::TurnExtensions::default(),
            compression_fallback: false,
        });
        let mut record = SessionRecord {
            session_id: runtime.id,
            forked_from_session_id: runtime.forked_from_session_id,
            lineage: SessionLineage {
                parent_session_id: runtime.parent_session_id,
                origin: runtime.origin,
                workspace: crate::AgentSessionWorkspace {
                    cwd: runtime.cwd,
                    execution_root: runtime.execution_root,
                    additional_roots: runtime.additional_roots,
                    branch: runtime.branch,
                },
                ephemeral: false,
            },
            created_at: runtime.created_at,
            settings: SessionSettings {
                pending_model: None,
                pending_effort: None,
                effective_input_capabilities,
                model,
                title: runtime.title,
                goal: runtime.goal,
                config: runtime.config,
                memory_contribution: runtime.memory_contribution,
                budget_policy: runtime.turn_budget_policy,
                compaction_prompt: None,
            },
            status: SessionStatus {
                lifecycle: runtime.lifecycle,
                generation: runtime.generation,
                revision: runtime.revision.value(),
                updated_at: runtime.updated_at,
                disposing: false,
                persisting_revision: None,
            },
            conversation: SessionConversation {
                history: Arc::new(model_context.into_iter().map(Arc::new).collect()),
                history_version: runtime.revision.value(),
                pending_history_mutations: Vec::new(),
                next_history_item_id: runtime.next_history_item_id,
                model_context_boundary: runtime.model_context_boundary,
                history_base: runtime.history_base,
                history_bytes,
                next_message_id: runtime.next_message_id,
            },
            journal: SessionJournal::empty(),
            runtime: SessionRuntime {
                turn,
                compaction: runtime.compaction.map(|snapshot| CompactionRecord {
                    snapshot,
                    cancellation: CancellationToken::default(),
                    operation_revision: runtime.revision.value(),
                }),
                usage: runtime.usage,
                context_window: runtime.context_window,
                activities: AgentActivityTracker::restore(runtime.activities),
                task_plan: runtime.task_plan,
                pending_user_input: runtime.pending_user_input,
                allowances: BTreeSet::new(),
                permission_mode: runtime.permission_mode,
                sandbox_mode: runtime.sandbox_mode,
                background_compaction: Default::default(),
                compression: runtime.compression.map(Arc::new),
                compression_head: None,
                compression_search: Default::default(),
                compression_runtime: Default::default(),
                reasoning_narrowing_logged: false,
                sent_request: None,
                wake_queue: runtime.wake_queue,
                wake_policy: Default::default(),
                background_terminals: Default::default(),
            },
        };
        // A state that was lost (it could not be read) is rebuilt from the
        // `compress` calls the window still holds.
        if record.runtime.compression.is_none() {
            record.runtime.compression = super::super::compression::inherited_state(
                &record,
                None,
                &record.conversation.history,
            );
        }
        if let Some(state) = record.runtime.compression.as_deref() {
            record.runtime.compression_runtime =
                super::super::compression::CompressionRuntime::loaded(
                    self.load_content_store(record.session_id),
                    Some(state),
                );
        }
        record
    }
}
