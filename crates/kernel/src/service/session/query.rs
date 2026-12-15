use super::*;

#[cfg(any(test, feature = "test-support"))]
type HistoryBacking = Arc<Vec<Arc<AgentHistoryItem>>>;

impl AgentService {
    pub fn snapshot(
        &self,
        session_id: AgentSessionId,
    ) -> Result<AgentSessionRuntimeSnapshot, AgentError> {
        self.refresh_session_image_input_capability_blocking(session_id)?;
        let cell = self.session(session_id)?;
        let record = cell.lock_after_persistence_blocking()?;
        Ok(snapshot(session_id, &record))
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn test_model_context(
        &self,
        session_id: AgentSessionId,
    ) -> Result<Vec<ConversationItem>, AgentError> {
        let cell = self.session(session_id)?;
        let record = cell.lock_after_persistence_blocking()?;
        Ok(history_contents(&record.conversation.history))
    }

    /// The session's queued wake events, left queued.
    #[cfg(any(test, feature = "test-support"))]
    pub fn test_wake_queue(
        &self,
        session_id: AgentSessionId,
    ) -> Result<Vec<crate::AgentWakeEvent>, AgentError> {
        let cell = self.session(session_id)?;
        let record = cell.lock_after_persistence_blocking()?;
        Ok(record.runtime.wake_queue.events.clone())
    }

    /// The session's hierarchical compression state.
    #[cfg(any(test, feature = "test-support"))]
    pub fn test_compression_state(
        &self,
        session_id: AgentSessionId,
    ) -> Result<Option<crate::AgentCompressionState>, AgentError> {
        let cell = self.session(session_id)?;
        let record = cell.lock_after_persistence_blocking()?;
        Ok(record.runtime.compression.as_deref().cloned())
    }

    /// The session's content store (`hierarchical`'s originals).
    #[cfg(any(test, feature = "test-support"))]
    pub fn test_content_store(
        &self,
        session_id: AgentSessionId,
    ) -> Result<Option<crate::AgentContentStore>, AgentError> {
        let cell = self.session(session_id)?;
        let record = cell.lock_after_persistence_blocking()?;
        Ok(record.runtime.compression_runtime.content_store().cloned())
    }

    /// Fixes the clock the session's message timestamps read, until it is
    /// fixed again or the session is loaded again; `None` reads the real
    /// one.
    #[cfg(any(test, feature = "test-support"))]
    pub fn test_fix_message_clock(
        &self,
        session_id: AgentSessionId,
        clock: Option<crate::AgentLocalTime>,
    ) -> Result<(), AgentError> {
        let cell = self.session(session_id)?;
        let mut record = cell.lock_after_persistence_blocking()?;
        record.runtime.compression_runtime.fixed_clock = clock;
        Ok(())
    }

    /// Replaces the session's hierarchical compression state in memory, as
    /// a corrupt one would be read.
    #[cfg(any(test, feature = "test-support"))]
    pub fn test_set_compression_state(
        &self,
        session_id: AgentSessionId,
        state: Option<crate::AgentCompressionState>,
    ) -> Result<(), AgentError> {
        let cell = self.session(session_id)?;
        let mut record = cell.lock_after_persistence_blocking()?;
        record.runtime.compression = state.map(Arc::new);
        Ok(())
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn test_history_backing(
        &self,
        session_id: AgentSessionId,
    ) -> Result<(HistoryBacking, u64), AgentError> {
        let cell = self.session(session_id)?;
        let record = cell.lock_after_persistence_blocking()?;
        Ok((
            record.conversation.history.clone(),
            record.conversation.history_version,
        ))
    }

    /// Loads one session by identity, without scanning the paged catalog.
    pub fn session_summary(
        &self,
        session_id: AgentSessionId,
    ) -> Result<AgentSessionSummary, AgentError> {
        self.activate_session(session_id)?;
        let cell = self.session(session_id)?;
        let record = cell.lock_after_persistence_blocking()?;
        Ok(session_summary(session_id, &record))
    }

    pub fn list_sessions_page(
        &self,
        request: AgentSessionListRequest,
    ) -> Result<AgentSessionPage, AgentError> {
        self.inner
            .history_store
            .list_sessions_page(request)
            .map_err(history_store_error)
    }

    /// The person's latest messages and `!` commands across the
    /// top-level sessions (`AgentHistoryStore::recent_user_messages`).
    pub fn recent_user_messages(
        &self,
        limit: usize,
        before: Option<u128>,
    ) -> Result<Vec<String>, AgentError> {
        self.inner
            .history_store
            .recent_user_messages(limit, before)
            .map_err(history_store_error)
    }

    /// Like `recent_user_messages`, preserving the origin of each input.
    pub fn recent_user_inputs(
        &self,
        limit: usize,
        before: Option<u128>,
    ) -> Result<Vec<crate::AgentRecentInput>, AgentError> {
        self.inner
            .history_store
            .recent_user_inputs(limit, before)
            .map_err(history_store_error)
    }

    /// Read the presentation boundary and in-flight step without activating
    /// another session or refreshing model capabilities.
    pub fn trajectory_state(
        &self,
        id: AgentSessionId,
    ) -> Result<(bool, Option<crate::trajectory::LiveTurn>), AgentError> {
        let cell = self.session(id)?;
        let record = cell.lock_after_persistence_blocking()?;
        let live = record
            .runtime
            .turn
            .as_ref()
            .filter(|turn| !turn.phase.is_terminal())
            .map(|turn| crate::trajectory::LiveTurn {
                turn: turn.id,
                step: turn.sampling_step,
                phase: turn.phase,
                request: record.conversation.measurements.live(),
                retrying: record.conversation.measurements.retrying(),
                calls: if matches!(
                    turn.phase,
                    AgentTurnPhase::RunningTools | AgentTurnPhase::WaitingForUserInput
                ) {
                    record
                        .runtime
                        .activities
                        .snapshots()
                        .rev()
                        .take_while(|s| s.kind != crate::AgentActivityKind::Sampling)
                        .filter(|s| s.kind == crate::AgentActivityKind::ToolInvocation)
                        .filter_map(live_call)
                        .collect()
                } else {
                    vec![]
                },
            });
        Ok((
            record.lineage.origin == Some(crate::AgentSessionOrigin::Side),
            live,
        ))
    }

    pub fn read_record_page(
        &self,
        request: &crate::trajectory::TrajectoryPageRequest,
        local_only: bool,
    ) -> Result<Option<crate::trajectory::records::RecordPage>, AgentError> {
        self.inner
            .history_store
            .list_record_page(request, local_only)
            .map_err(|e| match e {
                AgentHistoryStoreError::InvalidCursor(message) => AgentError::InvalidInput(message),
                error => history_store_error(error),
            })
    }

    pub fn read_transcript_page(
        &self,
        request: AgentTranscriptPageRequest,
    ) -> Result<AgentTranscriptPage, AgentError> {
        self.inner
            .history_store
            .list_items_page(request)
            .map_err(history_store_error)
    }

    pub fn read_turn_page(
        &self,
        request: AgentTurnPageRequest,
    ) -> Result<AgentTranscriptPage, AgentError> {
        self.inner
            .history_store
            .list_turn_items_page(request)
            .map_err(history_store_error)
    }

    pub fn open_session(
        &self,
        session_id: AgentSessionId,
        page_size: usize,
    ) -> Result<AgentSessionOpenResult, AgentError> {
        self.open_loaded_session(session_id, page_size)
    }

    pub fn activate_session(&self, session_id: AgentSessionId) -> Result<(), AgentError> {
        self.ensure_session_loaded(session_id, Arc::new(UnavailableRecoveredModel))
    }

    /// Whether this process has `session_id` in memory. A session on disk
    /// and not in memory is one whose process is gone: it needs a
    /// transport before it can run a turn, which `activate_session` and
    /// `activate_model_session` give it.
    pub fn is_session_loaded(&self, session_id: AgentSessionId) -> bool {
        self.inner.sessions.contains(session_id)
    }

    /// The Provider and model `session_id` recorded, read from memory or,
    /// when this process has not loaded it, from the history store. It is
    /// what decides which Provider serves a recovered session, so it is
    /// read before the session is loaded with any transport.
    pub fn recovered_session_config(
        &self,
        session_id: AgentSessionId,
    ) -> Result<AgentSessionConfig, AgentError> {
        if let Ok(cell) = self.session(session_id) {
            let record = cell.lock_after_persistence_blocking()?;
            return Ok(record.settings.config.clone());
        }
        Ok(self.recovered_runtime(session_id)?.config)
    }

    #[allow(
        clippy::too_many_arguments,
        reason = "independent inputs that a parameter struct would only regroup"
    )]
    pub fn activate_model_session<'a>(
        &self,
        protocol: ModelApiProtocol,
        address: impl Into<ModelAddress<'a>>,
        credential: Option<String>,
        headers: Vec<hanafubuki_agent_model_api::ModelHeader>,
        request_retry_policy: ModelRetryPolicy,
        compaction_capability: hanafubuki_agent_model_api::ModelCompactionCapability,
        configured_facts: crate::AgentConfiguredModelFacts,
        session_id: AgentSessionId,
    ) -> Result<(), AgentError> {
        let address = address.into();
        let base_url = address.base_url;
        let model = configured_model(
            protocol,
            self.model_endpoint(protocol, address)?,
            credential,
            headers,
            request_retry_policy,
            compaction_capability,
            self.model_proxy(),
        )?;
        self.ensure_session_loaded(session_id, model.clone())?;
        let cell = self.session(session_id)?;
        let mut guard = cell.lock_after_persistence_blocking()?;
        let record = &mut *guard;
        self.name_model_provider_at(&record.settings.config.provider_id, protocol, base_url);
        // A running turn does not hold activation back: it takes the model
        // at its next request, as `set_session_model_configuration` does.
        // What cannot move under it is the compaction, which is refused
        // below by its own reconciled configuration.
        let compaction = reconciled_compaction_config(record, model.compaction_capability());
        // Recovery has no bound route until its first provider activation.
        let bound_route_changed = record
            .settings
            .model
            .route_key(&record.settings.config.model)
            .is_some_and(|route| Some(route) != model.route_key(&record.settings.config.model));
        let measured_route_changed = record.runtime.usage.is_some_and(|usage| {
            usage.context_consumed_tokens.is_some()
                && usage.context_route
                    != Some(SessionRecord::model_context_route(
                        &record.settings.config,
                        model.as_ref(),
                    ))
        });
        let route_changed = bound_route_changed || measured_route_changed;
        // What the person configured for the model now; the session takes
        // it from its next turn (the window at that turn's admission).
        let facts_changed = record.settings.config.configured_facts != configured_facts
            && !has_active_operation(record)
            && ensure_no_staged_commit(record).is_ok();
        if compaction.is_none() && !facts_changed && !route_changed {
            record.settings.model = self.learning_model_port(
                model,
                record.settings.config.model.clone(),
                super::model_facts::configured_facts(&record.settings.config),
            );
            return Ok(());
        }
        let previous = record.rollback_state();
        if let Some(config) = compaction {
            // The configured remote compaction changed since the session
            // last took it: compaction checks the transport against the
            // session. A background result made with the old
            // implementation is unusable.
            record.cancel_background_compaction();
            record.settings.config = config;
        }
        if facts_changed {
            record.settings.config.configured_facts = configured_facts;
        }
        if route_changed {
            let config = &mut record.settings.config;
            let window = self.session_context_window(
                config.configured_facts.context_window_tokens,
                model.as_ref(),
                &config.model,
            );
            config.set_context_window(window);
            record.cancel_background_compaction();
            if let Some(usage) = record.runtime.usage.as_mut() {
                usage.context_window_tokens = record.settings.config.context_window_tokens;
                usage.clear_context_measurement();
            }
        }
        record.settings.model = self.learning_model_port(
            model,
            record.settings.config.model.clone(),
            super::model_facts::configured_facts(&record.settings.config),
        );
        // Not a revision: no snapshot shows the capability or the facts,
        // and a caller that read the revision before this activation must
        // not find it stale.
        let staged = StagedPersistence::commit(&cell, record, previous);
        drop(guard);
        self.persist_staged_blocking(staged)
    }

    pub(super) fn open_loaded_session(
        &self,
        session_id: AgentSessionId,
        page_size: usize,
    ) -> Result<AgentSessionOpenResult, AgentError> {
        let (runtime, durable_revision) = match self.snapshot(session_id) {
            Ok(snapshot) => {
                let durable_revision = self
                    .inner
                    .history_store
                    .load_runtime_state(session_id)
                    .map_err(history_store_error)?
                    .revision;
                (snapshot, durable_revision)
            }
            Err(AgentError::SessionNotFound) => {
                let persisted = self
                    .inner
                    .history_store
                    .load_runtime_state(session_id)
                    .map_err(history_store_error)?;
                let durable_revision = persisted.revision;
                (persisted_runtime_snapshot(persisted), durable_revision)
            }
            Err(error) => return Err(error),
        };
        let transcript_revision =
            AgentRevision::new(runtime.revision.value().min(durable_revision.value()));
        let transcript = self.read_transcript_page(AgentTranscriptPageRequest {
            session_id,
            page_size,
            cursor: None,
            direction: AgentHistorySortDirection::Descending,
            through_revision: Some(transcript_revision),
        })?;
        let through_revision = transcript.through_revision;
        let next_event_sequence = runtime.next_event_sequence;
        Ok(AgentSessionOpenResult {
            runtime,
            transcript,
            through_revision,
            next_event_sequence,
        })
    }
}

/// The session's config with the transport's compaction `capability`, when
/// it differs and the session is idle; a capability the session's protocol
/// cannot use is left to fail at compaction, as it would after `/model`.
fn reconciled_compaction_config(
    record: &SessionRecord,
    capability: hanafubuki_agent_model_api::ModelCompactionCapability,
) -> Option<AgentSessionConfig> {
    if record.settings.config.compaction_capability == capability
        || has_active_operation(record)
        || ensure_no_staged_commit(record).is_err()
    {
        return None;
    }
    let mut config = record.settings.config.clone();
    config.compaction_capability = capability;
    normalize_session_config(&mut config);
    (config.compaction_capability == capability).then_some(config)
}
fn live_call(activity: &crate::AgentActivitySnapshot) -> Option<crate::trajectory::LiveCall> {
    use crate::{trajectory::RowStatus, AgentActivityPhase as Phase};
    let status = match activity.phase {
        Phase::Running => RowStatus::Running,
        Phase::WaitingForApproval | Phase::WaitingForUserInput | Phase::WaitingForCleanup => {
            RowStatus::Waiting
        }
        Phase::Failed => RowStatus::Failed,
        Phase::Succeeded => RowStatus::Completed,
        Phase::Cancelled => RowStatus::Cancelled,
        Phase::Interrupted => RowStatus::Interrupted,
    };
    Some(crate::trajectory::LiveCall {
        call_id: activity.call_id.clone()?,
        status,
        started_ms: activity.started_at as u64,
        elapsed_ms: activity
            .finished_at
            .map(|end| end.saturating_sub(activity.started_at) as u64),
    })
}
