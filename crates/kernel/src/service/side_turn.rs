//! An interactive side request can extend the exact last successful sampling
//! request without changing the conversation or dispatching tools. The
//! basis is transient, tied to the settled turn, and can be claimed once.
use super::*;
use hanafubuki_agent_model_api::{ModelToolChoice, ModelUsage, ToolSpec};

#[derive(Clone)]
pub(super) struct SideTurnBasis {
    request: ModelRequest,
    route: [u8; 32],
    history_version: u64,
}

impl AgentService {
    pub(super) async fn capture_side_turn_basis(
        &self,
        identity: TurnIdentity,
        mut request: ModelRequest,
        output: &[ConversationItem],
        reported: Option<ModelUsage>,
        complete: bool,
    ) -> Result<(), AgentError> {
        let cell = self.session(identity.session_id)?;
        let mut record = cell.lock_after_persistence().await?;
        let route = record.context_route();
        let history_version = record.conversation.history_version;
        let turn = exact_turn_mut(&mut record, identity)?;
        turn.side_turn_basis = None;
        // A protocol alone is not evidence that a compatible endpoint uses
        // a prompt cache. Require the actual preceding response to report it.
        if !complete
            || turn.origin != crate::AgentTurnOrigin::User
            || !turn.model_session.supports_cached_side_turn()
            || turn.model_session.route_key(&request.model).is_none()
            || !reported.is_some_and(|usage| {
                usage.cache_read_tokens.is_some() || usage.cache_write_tokens.is_some()
            })
            || request.output_format.is_some()
            || request
                .tools
                .iter()
                .any(|tool| matches!(tool, ToolSpec::HostedWebSearch(_)))
        {
            return Ok(());
        }
        request
            .input
            .extend(output.iter().filter_map(ConversationItem::as_model_input));
        // Keep the advertised definitions for the cache prefix but forbid
        // invocation at the wire boundary; no loop or tool dispatcher is entered.
        request.tool_choice = ModelToolChoice::None;
        turn.side_turn_basis = Some(Arc::new(SideTurnBasis {
            request,
            route,
            history_version,
        }));
        Ok(())
    }

    /// Samples an auxiliary prompt from an exact completed user turn, once.
    /// A missing or stale basis, unsupported route, or cancelled/invalid reply
    /// yields no text. It never writes conversation items or invokes tools.
    pub async fn sample_cached_side_turn(
        &self,
        session_id: AgentSessionId,
        turn_id: AgentTurnId,
        generation: AgentGeneration,
        prompt: String,
        maximum_reply_bytes: usize,
        cancellation: CancellationToken,
    ) -> Result<Option<String>, AgentError> {
        let identity = TurnIdentity {
            session_id,
            turn_id,
            generation,
        };
        if cancellation.is_cancelled() {
            return Ok(None);
        }
        let (basis, model) = {
            let cell = self.session(session_id)?;
            let mut record = cell.lock_after_persistence().await?;
            if !eligible(&record, identity) {
                return Ok(None);
            }
            let Some(turn) = record.runtime.turn.as_mut() else {
                return Ok(None);
            };
            let Some(basis) = turn.side_turn_basis.take() else {
                return Ok(None);
            };
            let model = turn.model_session.clone();
            if !matches_basis(&record, &basis) {
                return Ok(None);
            }
            (basis, model)
        };
        let mut request = basis.request.clone();
        request.input.push(ModelInputItem::user_text(prompt));
        let child = cancellation.child();
        let sample = collect(model, request, maximum_reply_bytes, child.clone());
        let result = tokio::select! {
            biased;
            result = sample => Some(result),
            () = self.wait_side_turn_invalid(identity, &basis, &child) => { child.cancel(); None }
        };
        let Some((text, reported)) = result else {
            return Ok(None);
        };
        if let Some(usage) = reported {
            self.record_side_turn_usage(session_id, usage).await?;
        }
        if child.is_cancelled() || !self.side_turn_valid(identity, &basis) {
            return Ok(None);
        }
        Ok(text)
    }

    fn side_turn_valid(&self, identity: TurnIdentity, basis: &SideTurnBasis) -> bool {
        self.inner.accepting.load(Ordering::Acquire)
            && self
                .inner
                .sessions
                .find(identity.session_id)
                .is_some_and(|cell| {
                    cell.lock().is_ok_and(|record| {
                        eligible(&record, identity) && matches_basis(&record, basis)
                    })
                })
    }

    async fn wait_side_turn_invalid(
        &self,
        identity: TurnIdentity,
        basis: &SideTurnBasis,
        cancellation: &CancellationToken,
    ) {
        while !cancellation.is_cancelled() && self.side_turn_valid(identity, basis) {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }

    async fn record_side_turn_usage(
        &self,
        session_id: AgentSessionId,
        reported: ModelUsage,
    ) -> Result<(), AgentError> {
        let cell = self.session(session_id)?;
        let staged = {
            let mut record = cell.lock_after_persistence().await?;
            if record.status.disposing || record.status.lifecycle == AgentSessionLifecycle::Archived
            {
                return Ok(());
            }
            let Some(previous_usage) = record.runtime.usage else {
                return Ok(());
            };
            let Some(added) = next_model_usage(&record, Some(reported), 0, 0)? else {
                return Ok(());
            };
            // Accounting changes only the cumulative totals; the main turn's
            // last-response values and context calibration remain its own.
            let usage = AgentModelUsage {
                cumulative_input_tokens: added.cumulative_input_tokens,
                cumulative_output_tokens: added.cumulative_output_tokens,
                cumulative_cache_read_tokens: added.cumulative_cache_read_tokens,
                cumulative_cache_write_tokens: added.cumulative_cache_write_tokens,
                cache_reporting_responses: added.cache_reporting_responses,
                ..previous_usage
            };
            let previous = record.rollback_state();
            record.runtime.usage = Some(usage);
            StagedPersistence::commit(&cell, &mut record, previous)
        };
        self.persist_staged(staged).await
    }
}

// Terminal settlement updates only display timing and durable item revision.
// That changes history_version without changing the model-visible input.
pub(super) fn rebase_after_terminal_timing(record: &mut SessionRecord, before: u64) {
    let route = record.context_route();
    let after = record.conversation.history_version;
    if let Some(basis) = record
        .runtime
        .turn
        .as_mut()
        .and_then(|turn| turn.side_turn_basis.as_mut())
    {
        if basis.route == route && basis.history_version == before {
            Arc::make_mut(basis).history_version = after;
        }
    }
}

fn matches_basis(record: &SessionRecord, basis: &SideTurnBasis) -> bool {
    record.context_route() == basis.route
        && record.conversation.history_version == basis.history_version
}

fn eligible(record: &SessionRecord, identity: TurnIdentity) -> bool {
    record.status.lifecycle == AgentSessionLifecycle::Available
        && !record.status.disposing
        && record.status.generation == identity.generation
        && record.lineage.parent_session_id.is_none()
        && !record
            .runtime
            .compaction
            .as_ref()
            .is_some_and(|compaction| !compaction.snapshot.status.is_terminal())
        && record.runtime.background_compaction.state().is_none()
        && exact_turn_identity(record, identity).is_ok_and(|turn| {
            turn.phase == AgentTurnPhase::Completed
                && turn.origin == crate::AgentTurnOrigin::User
                && turn.final_answer_message_id.is_some()
        })
}

async fn collect(
    model: Arc<dyn ModelSession>,
    request: ModelRequest,
    maximum_reply_bytes: usize,
    cancellation: CancellationToken,
) -> (Option<String>, Option<ModelUsage>) {
    let Ok(mut stream) = model.stream(request, cancellation).await else {
        return (None, None);
    };
    let mut reply = String::new();
    let mut completed = String::new();
    let mut invalid = false;
    while let Some(Ok(event)) = stream.next().await {
        match event {
            ModelEvent::OutputItemCompleted {
                item: ModelOutputItem::AssistantMessage { text, .. },
            } if !invalid => {
                if completed.len().saturating_add(text.len()) > maximum_reply_bytes {
                    invalid = true;
                } else {
                    completed.push_str(&text);
                }
            }
            ModelEvent::OutputItemAdded { item } | ModelEvent::OutputItemCompleted { item } => {
                match item {
                    ModelOutputItem::ToolCall { .. }
                    | ModelOutputItem::Compaction { .. }
                    | ModelOutputItem::Other { .. } => invalid = true,
                    _ => {}
                }
            }
            ModelEvent::AssistantTextDelta { delta, .. } if !invalid => {
                if reply.len().saturating_add(delta.len()) > maximum_reply_bytes {
                    invalid = true;
                } else {
                    reply.push_str(&delta);
                }
            }
            ModelEvent::FreeformInputDelta { .. } | ModelEvent::ToolArgumentsDelta { .. } => {
                invalid = true
            }
            ModelEvent::ResponseCompleted {
                usage, end_turn, ..
            } => {
                return (
                    (!invalid && end_turn != Some(false)).then_some(if completed.is_empty() {
                        reply
                    } else {
                        completed
                    }),
                    usage,
                );
            }
            ModelEvent::ResponseIncomplete { usage, .. } => return (None, usage),
            _ => {}
        }
    }
    (None, None)
}
