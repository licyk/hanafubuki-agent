use super::*;

mod events;
mod finalize;
mod preview;
mod reasoning;
mod speed;

use events::stream_event;
pub(in crate::service) use reasoning::PendingReasoning;

/// What the model stream has produced so far, keyed by item in arrival order.
struct StreamedResponse {
    started_response_id: Option<String>,
    item_order: Vec<String>,
    pending_items: HashMap<String, PendingModelItem>,
    streamed_output_bytes: usize,
    saw_output_item: bool,
    plan_mode: bool,
    sampling_step: u32,
    /// The step's memory policy: what of a streaming answer is shown, and
    /// what the final answer cites.
    memory: crate::memory::StepMemoryPolicy,
    /// The provider's reason when the response stopped before it finished:
    /// the output streamed so far is kept, unfinished items as they stand.
    incomplete: Option<String>,
    generation_speed: speed::GenerationSpeed,
}

/// The completed response, ready to commit and publish.
struct FinalizedResponse {
    has_tool_calls: bool,
    items: Vec<AgentSamplingItem>,
    draft: Vec<ConversationItem>,
    tool_calls: Vec<ModelToolCall>,
    committed_memory_citations: Vec<crate::AgentMemoryCitationSnapshot>,
    completion_segments: Vec<(AgentMessageId, plan_output::PlanOutputSegment)>,
    completed_plans: Vec<AgentMessageId>,
    last_agent_message_id: Option<AgentMessageId>,
}

impl StreamedResponse {
    fn new(sampling_step: u32, plan_mode: bool, memory: crate::memory::StepMemoryPolicy) -> Self {
        Self {
            started_response_id: None,
            item_order: Vec::new(),
            pending_items: HashMap::new(),
            streamed_output_bytes: 0,
            saw_output_item: false,
            plan_mode,
            sampling_step,
            memory,
            incomplete: None,
            generation_speed: speed::GenerationSpeed::start(),
        }
    }
}

impl AgentService {
    #[allow(
        clippy::too_many_arguments,
        reason = "independent inputs that a parameter struct would only regroup"
    )]
    pub(super) async fn run_sampling_request_once(
        &self,
        identity: TurnIdentity,
        attempt: u32,
        model: Arc<dyn ModelSession>,
        request: ModelRequest,
        tool_plan: AgentToolPlan,
        memory: crate::memory::StepMemoryPolicy,
        cancellation: CancellationToken,
        event_sink: &dyn AgentEventSink,
    ) -> Result<SamplingOutput, AgentError> {
        let sample_started = Instant::now();
        log::debug!(
            "agent_diag stage=model.stream.connect.begin session_id={} turn_id={} generation={}",
            identity.session_id,
            identity.turn_id,
            identity.generation
        );
        let bytes_per_token = self
            .session(identity.session_id)?
            .lock()?
            .settings
            .config
            .bytes_per_token();
        let mut basis = self
            .inner
            .registries
            .measurements
            .subscribed()
            .then(RequestBasis::default);
        let composition =
            composition::compose_with_basis(&request, &tool_plan, bytes_per_token, basis.as_mut())?;
        let estimated_input_tokens = composition.total_tokens;
        let clock = self
            .capture_sent_request(identity, attempt, composition, basis)
            .await?;
        let mut stream = model
            .stream(request.clone(), cancellation.clone())
            .await
            .map_err(map_model_error)?;
        log::debug!(
            "agent_diag stage=model.stream.connect.end session_id={} turn_id={} generation={} outcome=ok elapsed_ms={}",
            identity.session_id,
            identity.turn_id,
            identity.generation,
            sample_started.elapsed().as_millis()
        );
        self.check_cancelled(identity)?;
        let sampling_step = self.current_sampling_step(identity)?;
        let plan_mode = self
            .session(identity.session_id)?
            .lock()?
            .settings
            .config
            .mode
            == crate::AgentSessionMode::Plan;
        let mut response = StreamedResponse::new(sampling_step, plan_mode, memory.clone());
        let mut previews = preview::InputPreviews::default();
        let (end_turn, completed_usage) = loop {
            let event = self
                .next_stream_event(identity, &mut stream, &response, clock.as_deref())
                .await?;
            self.check_cancelled(identity)?;
            if let Some(update) = previews.observe(
                &event,
                &tool_plan,
                &self.inner.registries.tool_presenters,
                self.inner.limits.maximum_tool_argument_bytes,
            ) {
                self.emit(identity, update, event_sink).await?;
            }
            if let Some(completion) = self
                .apply_model_event(identity, &mut response, event, event_sink)
                .await?
            {
                break completion;
            }
        };
        let streamed_output_bytes = response.streamed_output_bytes;
        let incomplete = response.incomplete.is_some();
        let measured_speed = response
            .generation_speed
            .measured(completed_usage, bytes_per_token);
        let FinalizedResponse {
            has_tool_calls,
            items,
            draft,
            tool_calls,
            committed_memory_citations,
            completion_segments,
            completed_plans,
            last_agent_message_id,
        } = self.finalize_sampling_items(response, end_turn, &tool_plan)?;
        let estimated_output_tokens = estimate_conversation_items_tokens(&draft)?;
        self.commit_sampling_response(
            identity,
            &draft,
            measurements::ResponseUsage {
                reported: completed_usage,
                estimated_input: estimated_input_tokens,
                estimated_output: estimated_output_tokens,
                incomplete,
                generation_millis: measured_speed.0,
                response_output_tokens: measured_speed.1,
            },
            event_sink,
        )
        .await?;
        self.capture_side_turn_basis(
            identity,
            request,
            &draft,
            completed_usage,
            !incomplete && !has_tool_calls && end_turn != Some(false),
        )
        .await?;
        for (message_id, segment) in completion_segments {
            self.emit_plan_output_segment(identity, message_id, sampling_step, segment, event_sink)
                .await?;
        }
        for message_id in completed_plans {
            self.emit(
                identity,
                AgentEventKind::ProposedPlanCompleted { message_id },
                event_sink,
            )
            .await?;
        }
        self.inner
            .registries
            .observers
            .notify(&AgentNotification::SamplingCommitted {
                session_id: identity.session_id,
                turn_id: identity.turn_id,
                generation: identity.generation,
                memory_citations: committed_memory_citations,
            });
        for item in &items {
            if let AgentSamplingItem::Assistant {
                message_id, phase, ..
            } = item
            {
                self.emit(
                    identity,
                    AgentEventKind::AssistantMessageCompleted {
                        message_id: *message_id,
                        phase: *phase,
                    },
                    event_sink,
                )
                .await?;
            }
        }
        let message_phase_present = items
            .iter()
            .any(|item| matches!(item, AgentSamplingItem::Assistant { phase: Some(_), .. }));
        let needs_follow_up = has_tool_calls || end_turn == Some(false);
        let provider_end_turn =
            end_turn.map_or("missing", |ended| if ended { "true" } else { "false" });
        log::debug!(
            "agent_diag stage=model.stream.complete session_id={} turn_id={} generation={} sampling_step={} tool_calls={} message_phase_present={} provider_end_turn={} needs_follow_up={} output_bytes={} elapsed_ms={}",
            identity.session_id,
            identity.turn_id,
            identity.generation,
            sampling_step,
            tool_calls.len(),
            message_phase_present,
            provider_end_turn,
            needs_follow_up,
            streamed_output_bytes,
            sample_started.elapsed().as_millis()
        );
        if !tool_calls.is_empty() {
            self.run_tools(
                identity,
                tool_calls.clone(),
                tool_plan,
                &memory,
                cancellation,
                event_sink,
            )
            .await?;
        }
        Ok(SamplingOutput {
            result: SamplingRequestResult {
                needs_follow_up,
                last_agent_message_id,
            },
            items,
            tool_calls,
            provider_end_turn: end_turn,
        })
    }

    async fn next_stream_event(
        &self,
        identity: TurnIdentity,
        stream: &mut hanafubuki_agent_model_api::ModelStream,
        response: &StreamedResponse,
        clock: Option<&measurements::OutputClock>,
    ) -> Result<ModelEvent, AgentError> {
        let stream_idle_timeout = self
            .turn_budget_policy(identity)?
            .model_stream_idle_timeout();
        let stream_idle_timeout_seconds = stream_idle_timeout.as_secs() as usize;
        let event = tokio::time::timeout(stream_idle_timeout, stream.next())
            .await
            .map_err(|_| AgentError::LimitExceeded {
                resource: "model stream idle timeout seconds",
                limit: stream_idle_timeout_seconds,
            })?
            .ok_or_else(|| {
                AgentError::Protocol("model stream ended before response completion".to_string())
            })?;
        let event = stream_event(event, response)?;
        if let Some(timer) = clock {
            timer.observe(&event);
        }

        Ok(event)
    }

    async fn emit_plan_output_segment(
        &self,
        identity: TurnIdentity,
        message_id: AgentMessageId,
        sampling_step: u32,
        segment: plan_output::PlanOutputSegment,
        event_sink: &dyn AgentEventSink,
    ) -> Result<(), AgentError> {
        let kind = match segment {
            plan_output::PlanOutputSegment::Normal(delta) => {
                AgentEventKind::AssistantTextDelta { message_id, delta }
            }
            plan_output::PlanOutputSegment::PlanStart => AgentEventKind::ProposedPlanStarted {
                message_id,
                sampling_step,
            },
            plan_output::PlanOutputSegment::PlanDelta(delta) => {
                AgentEventKind::ProposedPlanDelta { message_id, delta }
            }
            plan_output::PlanOutputSegment::PlanEnd => return Ok(()),
        };
        self.emit(identity, kind, event_sink).await
    }
}
