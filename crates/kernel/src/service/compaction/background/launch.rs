use super::*;

use crate::service::compaction::source::compaction_source;

impl AgentService {
    /// Starts a background summary when the input lies between the background and
    /// foreground thresholds. Before sampling, admission supplies the pending
    /// request's count. After sampling the session holds the committed count.
    pub(in crate::service) async fn maybe_launch_background_compaction(
        &self,
        identity: TurnIdentity,
        step: &SamplingStep,
        active_tokens: Option<CompactionDecision>,
    ) {
        if let Err(error) = self
            .launch_background_compaction(identity, step, active_tokens)
            .await
        {
            log::debug!(
                "agent_diag stage=compaction.background_launch session_id={} outcome=skipped error={}",
                identity.session_id,
                bounded_diagnostic(error.to_string())
            );
        }
    }

    async fn launch_background_compaction(
        &self,
        identity: TurnIdentity,
        step: &SamplingStep,
        active_tokens: Option<CompactionDecision>,
    ) -> Result<(), AgentError> {
        let cell = self.session(identity.session_id)?;
        let launchable = |record: &SessionRecord| {
            launch_attempt(
                record,
                identity,
                active_tokens,
                self.inner.accepting.load(Ordering::Acquire),
                self.max_output_tokens(record),
            )
        };
        // Checked again under the lock below; this spares a session that
        // will not launch the load of its images.
        if launchable(&*cell.lock()?)?.is_none() {
            return Ok(());
        }
        let images = self.load_history_images(identity.session_id).await?;
        let transport = CompactionTransport {
            model: step.model.clone(),
            tool_plan: step.tool_plan.clone(),
            prompt: step.prompt.clone(),
        };
        let (plan, run) = {
            let mut guard = cell.lock_after_persistence().await?;
            let record = &mut *guard;
            let Some((attempt, decision)) = launchable(record)? else {
                return Ok(());
            };
            self.refresh_image_input(record);
            let reasoning = self.request_reasoning(record);
            let source = compaction_source(
                record,
                AgentCompactionPhase::Background,
                Some(identity),
                &images,
                &transport,
                reasoning,
            )?;
            let id = self.allocate_compaction_id();
            record.cancel_background_compaction();
            let observation = self.inner.registries.measurements.subscribed().then(|| {
                let mut info = CompactionInfo::new(
                    CompactionStage::Running,
                    &record.settings.config,
                    attempt.window_id,
                    now_millis_u64(),
                );
                info.turn = Some(identity.turn_id);
                info.id = Some(id);
                info.source_revision = Some(source.revision);
                info.decision = Some(decision);
                info.phase = Some(AgentCompactionPhase::Background);
                info.reason = Some(AgentCompactionReason::ContextLimit);
                info.implementation = Some(attempt.implementation);
                record
                    .conversation
                    .measurements
                    .pending
                    .push(Measurement::Compaction(Box::new(info.clone())));
                (Instant::now(), Box::new(info))
            });
            let run = Arc::new(BackgroundRun {
                observation,
                attempt: attempt.clone(),
                turn_generation: identity.generation,
                cancellation: CancellationToken::default(),
                outcome: Mutex::new(BackgroundOutcome::Running),
            });
            let plan = source.into_plan(
                CompactionIdentity {
                    session_id: identity.session_id,
                    id,
                    generation: AgentCompactionGeneration::new(0),
                },
                AgentCompactionPhase::Background,
                run.cancellation.clone(),
                transport,
                images,
            );
            let slot = &mut record.runtime.background_compaction;
            slot.last_attempt = Some(attempt);
            slot.run = Some(run.clone());
            // Registered before the lock is released: a shutdown that cancels
            // the slot after this waits for the task.
            self.inner
                .managed_background
                .lock()
                .insert((identity.session_id, plan.identity.id));
            (plan, run)
        };
        let guard = BackgroundTaskGuard {
            service: self.clone(),
            session_id: identity.session_id,
            id: plan.identity.id,
            run: run.clone(),
        };
        let service = self.clone();
        tokio::spawn(async move {
            let _guard = guard;
            let result = hanafubuki_agent_foundation::panic::catch_panic_async(
                service.execute_compaction_inner(&plan, None),
            )
            .await;
            service
                .finish_background_compaction(plan, &run, result)
                .await;
        });
        Ok(())
    }

    /// Keeps the run's result for the next checkpoint, and records its usage
    /// in the session's now, adopted or not: it counts toward no turn.
    async fn finish_background_compaction(
        &self,
        plan: CompactionPlan,
        run: &BackgroundRun,
        result: Result<Result<CompactionSample, AgentError>, String>,
    ) {
        let session_id = plan.identity.session_id;
        if !matches!(result, Ok(Ok(_))) {
            if let Some(cell) = self.inner.sessions.find(session_id) {
                run.defer(
                    &cell,
                    if run.cancellation.is_cancelled() {
                        CompactionStage::Cancelled
                    } else {
                        CompactionStage::Failed
                    },
                );
            }
        }
        let outcome = match result {
            Ok(Ok(sample)) => {
                if let Err(error) = self.record_background_usage(session_id, run, &sample).await {
                    log::debug!(
                        "agent_diag stage=compaction.background_usage session_id={session_id} outcome=error error={}",
                        bounded_diagnostic(error.to_string())
                    );
                }
                BackgroundOutcome::Ready(Box::new((plan, sample)))
            }
            Ok(Err(error)) => {
                log::debug!(
                    "agent_diag stage=compaction.background session_id={session_id} outcome=discarded error={}",
                    bounded_diagnostic(error.to_string())
                );
                BackgroundOutcome::Spent
            }
            Err(message) => {
                log::error!("background compaction panicked session_id={session_id}: {message}");
                self.inner
                    .kernel_faults
                    .kernel_fault("background compaction", &message);
                BackgroundOutcome::Spent
            }
        };
        *run.outcome.lock() = outcome;
        if let Some(cell) = self.inner.sessions.find(session_id) {
            cell.notify_terminal();
        }
    }

    /// Adds a background compaction's usage to the session's, persisted but
    /// not a revision: it changes nothing a caller checks a revision for.
    async fn record_background_usage(
        &self,
        session_id: AgentSessionId,
        run: &BackgroundRun,
        sample: &CompactionSample,
    ) -> Result<(), AgentError> {
        let cell = self.session(session_id)?;
        let staged = {
            let mut guard = cell.lock_after_persistence().await?;
            let record = &mut *guard;
            if record.status.disposing || record.status.lifecycle == AgentSessionLifecycle::Archived
            {
                return Ok(());
            }
            let stage = if run.cancellation.is_cancelled() || !run.attempt.matches(record) {
                CompactionStage::Discarded
            } else {
                CompactionStage::Generated
            };
            let charged = Some(super::super::status::compaction_usage(sample));
            let Some(mut usage) = next_model_usage(
                record,
                sample.reported_usage,
                sample.estimated_input_tokens,
                sample.estimated_output_tokens,
            )?
            else {
                run.note(record, stage, charged);
                return Ok(());
            };
            // It measured the compacted history, not the session's context.
            usage.context_consumed_tokens = record
                .runtime
                .usage
                .and_then(|value| value.context_consumed_tokens);
            usage.context_reported_tokens = record
                .runtime
                .usage
                .and_then(|value| value.context_reported_tokens);
            usage.context_route = record.runtime.usage.and_then(|value| value.context_route);
            usage.context_estimated_tokens = record
                .runtime
                .usage
                .and_then(|value| value.context_estimated_tokens);
            let previous = record.rollback_state();
            record.runtime.usage = Some(usage);
            run.note(record, stage, charged);
            StagedPersistence::commit(&cell, record, previous)
        };
        self.persist_staged(staged).await
    }
}

/// The attempt to launch for the turn `identity` now, if any: the session's
/// strategy is `background` with automatic compaction on, the turn runs, is
/// not cancelled, its context is in the
/// background band, a turn completed before it, and the session has no
/// usable result or run already and did not try these inputs.
fn launch_attempt(
    record: &SessionRecord,
    identity: TurnIdentity,
    active_tokens: Option<CompactionDecision>,
    accepting: bool,
    max_output_tokens: Option<u64>,
) -> Result<Option<(BackgroundAttempt, CompactionDecision)>, AgentError> {
    let config = &record.settings.config;
    if !accepting
        || config.compaction_strategy != crate::AgentCompactionStrategy::Background
        || !config.auto_compaction_enabled
        || record.runtime.context_window.new_context_requested
        || record
            .runtime
            .compaction
            .as_ref()
            .is_some_and(|value| !value.snapshot.status.is_terminal())
    {
        return Ok(None);
    }
    let turn = exact_turn_identity(record, identity)?;
    if turn.phase.is_terminal() || turn.cancellation.is_cancelled() {
        return Ok(None);
    }
    let Some(threshold) = turn
        .extensions
        .get::<crate::AgentBackgroundCompactionThreshold>()
    else {
        return Ok(None);
    };
    let active = active_tokens
        .and_then(|decision| decision.active)
        .or_else(|| {
            record
                .runtime
                .usage
                .and_then(|usage| usage.context_consumed_tokens)
        });
    let Some(active) = active else {
        return Ok(None);
    };
    if !in_background_band(active, threshold.percent, config, max_output_tokens) {
        return Ok(None);
    }
    let history = &record.conversation.history;
    let Some(current) = history.iter().position(|item| {
        matches!(&item.content, ConversationItem::TurnStart { turn_id } if *turn_id == identity.turn_id)
    }) else {
        return Ok(None);
    };
    if !history[..current]
        .iter()
        .any(|item| matches!(item.content, ConversationItem::TurnStart { .. }))
    {
        return Ok(None);
    }
    let attempt = BackgroundAttempt {
        window_id: record.runtime.context_window.window_id,
        compacted_items: current,
        model: config.model.clone(),
        implementation: AgentCompactionImplementation::from(config.compaction_capability),
    };
    let slot = &record.runtime.background_compaction;
    let usable = slot
        .run
        .as_ref()
        .is_some_and(|run| run.attempt.matches(record) && run.outcome.lock().state().is_some());
    if usable || slot.last_attempt.as_ref() == Some(&attempt) {
        return Ok(None);
    }
    let mut decision = active_tokens.unwrap_or_else(|| {
        let mut decision = CompactionDecision::from_source(DecisionSource::LastContext);
        decision.active = Some(active);
        decision.threshold = AgentContextTokenStatus::calculate(
            active,
            config.context_window_tokens,
            max_output_tokens,
            config.auto_compaction_enabled,
            config.auto_compact_threshold_percent,
        )
        .proactive_compaction_token_limit;
        decision.output_reserve = config
            .context_window_tokens
            .map(|w| AgentContextTokenStatus::output_reserve(w, max_output_tokens));
        decision
    });
    decision.background_threshold = config
        .context_window_tokens
        .map(|w| background_limit(w, threshold.percent));
    Ok(Some((attempt, decision)))
}

/// At or over the background threshold and under the foreground one.
pub(in crate::service::compaction) fn in_background_band(
    active: u64,
    threshold_percent: u8,
    config: &AgentSessionConfig,
    max_output_tokens: Option<u64>,
) -> bool {
    let Some(window) = config.context_window_tokens else {
        return false;
    };
    active >= background_limit(window, threshold_percent)
        && !AgentContextTokenStatus::calculate(
            active,
            config.context_window_tokens,
            max_output_tokens,
            config.auto_compaction_enabled,
            config.auto_compact_threshold_percent,
        )
        .token_limit_reached
}

fn background_limit(window: u64, percent: u8) -> u64 {
    u64::try_from((u128::from(window) * u128::from(percent)) / 100).unwrap_or(u64::MAX)
}
