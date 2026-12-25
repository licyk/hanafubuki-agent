use hanafubuki_agent_contracts::ToolLifecycleCall;

use super::*;

/// A call that ran to an output, waiting for its commit.
struct CompletedCall {
    call: ModelToolCall,
    started: Instant,
    timing: Option<measurements::ToolTiming>,
    output: AgentToolOutput,
    memory_context_effect: crate::AgentMemoryContextEffect,
    /// What the call's post-tool-use hooks added, committed after the
    /// step's outputs.
    hook_context: Vec<ConversationItem>,
    /// A compression tool that changes the state, applied at the commit.
    compression: Option<crate::AgentCoreTool>,
}

impl AgentService {
    /// Runs one step's calls together and commits each output as soon as
    /// every earlier call's has been, so history keeps call order. A call
    /// that ends in an error (the turn's cancellation among them) commits
    /// nothing; the others still run to their end and commit, because their
    /// effects happened, and the step then returns the first error. The
    /// calls left without an output get the synthetic "interrupted" one at
    /// the turn's terminal commit.
    ///
    /// At most the turn budget's `maximum_tool_calls_per_step` calls run at
    /// once. The rest wait in this step's queue, and each completion starts
    /// the next queued call, so a step with more calls than the budget
    /// drains instead of failing.
    pub(in crate::service) async fn run_tools(
        &self,
        identity: TurnIdentity,
        calls: Vec<ModelToolCall>,
        tool_plan: AgentToolPlan,
        memory: &crate::memory::StepMemoryPolicy,
        cancellation: CancellationToken,
        event_sink: &dyn AgentEventSink,
    ) -> Result<(), AgentError> {
        self.reserve_tool_invocations(identity, calls.len()).await?;
        let budget = self.turn_budget_policy(identity)?;
        let maximum_in_flight = budget.maximum_in_flight_tools;
        let calls_per_step = budget.maximum_tool_calls_per_step;
        let mut runtime = crate::ToolCallRuntime::new(tool_plan, maximum_in_flight)
            .map_err(|error| AgentError::Protocol(error.to_string()))?;
        runtime.exclude_external_context =
            memory.excludes_external_context().unwrap_or_else(|error| {
                log::warn!("memory policy unavailable: {error}");
                false
            });
        let mut queued = calls;
        let mut pending = Vec::with_capacity(calls_per_step.min(queued.len()));
        for _ in 0..calls_per_step.min(queued.len()) {
            let mut call = queued.remove(0);
            let disposition = self
                .start_call(identity, &mut call, &runtime, event_sink)
                .await?;
            pending.push(self.run_call(
                identity,
                call,
                disposition,
                &runtime,
                cancellation.clone(),
                event_sink,
            ));
        }
        let count = pending.len() + queued.len();
        let mut calls = crate::CompletionSet::new(pending);
        let mut results = std::iter::repeat_with(|| None)
            .take(count)
            .collect::<Vec<Option<Result<CompletedCall, AgentError>>>>();
        let mut next_commit = 0;
        let mut first_error = None;
        let mut hook_context = Vec::new();
        while let Some((index, result)) = calls.next().await {
            results[index] = Some(result);
            while let Some(result) = results.get_mut(next_commit).and_then(Option::take) {
                next_commit += 1;
                match result {
                    Ok(mut completed) => {
                        hook_context.append(&mut completed.hook_context);
                        self.commit_completed_call(identity, completed, memory, event_sink)
                            .await?
                    }
                    Err(error) => {
                        first_error.get_or_insert(error);
                    }
                }
            }
            if !queued.is_empty() && calls.in_flight() < calls_per_step {
                let mut call = queued.remove(0);
                let disposition = self
                    .start_call(identity, &mut call, &runtime, event_sink)
                    .await?;
                calls.push(self.run_call(
                    identity,
                    call,
                    disposition,
                    &runtime,
                    cancellation.clone(),
                    event_sink,
                ));
            }
        }
        if let Some(error) = first_error {
            return Err(error);
        }
        self.check_cancelled(identity)?;
        if !hook_context.is_empty() {
            self.commit_history(identity, &hook_context, event_sink)
                .await?;
        }
        Ok(())
    }

    /// Announces one call: its disposition, the running-tools phase and the
    /// `ToolStarted` event. The caller builds the call's future.
    async fn start_call(
        &self,
        identity: TurnIdentity,
        call: &mut ModelToolCall,
        runtime: &crate::ToolCallRuntime,
        event_sink: &dyn AgentEventSink,
    ) -> Result<CallDisposition, AgentError> {
        let disposition = CallDisposition::of(runtime.catalog(), call);
        let disposition = super::shell_patch::route(runtime.catalog(), call, disposition);
        log::debug!(
            "agent_diag stage=tool.core.begin session_id={} turn_id={} generation={}",
            identity.session_id,
            identity.turn_id,
            identity.generation
        );
        self.check_cancelled(identity)?;
        trace_tool_call(identity, call);
        self.set_phase_and_emit(
            identity,
            AgentTurnPhase::RunningTools,
            AgentEventKind::ToolStarted {
                call_id: call.call_id.clone(),
                name: disposition.tool_name(call).to_string(),
                presentation: disposition
                    .presentation(&self.inner.registries.tool_presenters, call),
            },
            event_sink,
        )
        .await?;
        Ok(disposition)
    }

    /// One call, from its disposition to its output.
    async fn run_call(
        &self,
        identity: TurnIdentity,
        call: ModelToolCall,
        disposition: CallDisposition,
        runtime: &crate::ToolCallRuntime,
        cancellation: CancellationToken,
        event_sink: &dyn AgentEventSink,
    ) -> Result<CompletedCall, AgentError> {
        let start_ms = self
            .inner
            .registries
            .measurements
            .subscribed()
            .then(now_millis_u64);
        let started = Instant::now();
        let plan = runtime.catalog();
        let mut hook_context = Vec::new();
        let mut compression = None;
        let (output, rejected) = match disposition {
            CallDisposition::Run(ref registration) => {
                let normalized = normalized_call(&call, registration);
                let hooks = plan.tool_lifecycle_hooks();
                let lifecycle = ToolLifecycleCall {
                    session_id: identity.session_id,
                    turn_id: identity.turn_id,
                    generation: identity.generation,
                    call_id: call.call_id.clone(),
                    tool_name: registration.model_spec.name.clone(),
                    arguments: normalized.arguments.clone(),
                };
                let denial = self
                    .run_pre_tool_use_hooks(identity, &lifecycle, hooks, &cancellation, event_sink)
                    .await?;
                let denied = denial.is_some();
                let output = match denial {
                    Some(reason) => {
                        AgentToolOutput::model_visible_error(json!({ "error": reason }))
                    }
                    None => {
                        let output = self
                            .execute_tool_call(
                                identity,
                                &normalized,
                                registration,
                                runtime,
                                cancellation.clone(),
                                event_sink,
                            )
                            .await?;
                        compression = match registration.binding {
                            crate::AgentPlannedToolBinding::Core(tool)
                                if tool.changes_compression_state() =>
                            {
                                Some(tool)
                            }
                            _ => None,
                        };
                        hook_context = self
                            .run_post_tool_use_hooks(
                                identity,
                                &lifecycle,
                                &output.output,
                                hooks,
                                &cancellation,
                                event_sink,
                            )
                            .await?;
                        output
                    }
                };
                (output, denied)
            }
            CallDisposition::Reject { ref output, .. } => {
                log::debug!(
                    "agent_diag stage=tool.reject session_id={} turn_id={} generation={} outcome=recoverable",
                    identity.session_id,
                    identity.turn_id,
                    identity.generation
                );
                (AgentToolOutput::clone(output), true)
            }
        };
        let memory_context_effect = match &disposition {
            _ if rejected || output.is_error() => crate::AgentMemoryContextEffect::None,
            CallDisposition::Run(registration)
                if matches!(
                    registration.binding,
                    crate::AgentPlannedToolBinding::PlanSearch
                ) && plan.selected_tools_pollute_memory(&output.selected_tools) =>
            {
                crate::AgentMemoryContextEffect::PollutesContribution
            }
            CallDisposition::Run(_) => crate::AgentMemoryContextEffect::None,
            CallDisposition::Reject { .. } => crate::AgentMemoryContextEffect::None,
        };
        let timing = start_ms.map(|start_ms| measurements::ToolTiming {
            start_ms,
            started,
            finished: Instant::now(),
            rejected,
        });
        self.emit(
            identity,
            AgentEventKind::ToolExecutionFinished {
                call_id: call.call_id.clone(),
                is_error: output.is_error(),
            },
            event_sink,
        )
        .await?;
        Ok(CompletedCall {
            call,
            started,
            timing,
            output,
            memory_context_effect,
            hook_context,
            compression,
        })
    }

    async fn commit_completed_call(
        &self,
        identity: TurnIdentity,
        completed: CompletedCall,
        memory: &crate::memory::StepMemoryPolicy,
        event_sink: &dyn AgentEventSink,
    ) -> Result<(), AgentError> {
        let CompletedCall {
            call,
            started,
            timing,
            output,
            memory_context_effect,
            hook_context: _,
            compression,
        } = completed;
        self.finish_tool_call(identity, &call, output, compression, timing, event_sink)
            .await?;
        if memory_context_effect == crate::AgentMemoryContextEffect::PollutesContribution {
            let pollution = match memory.excludes_external_context() {
                Ok(true) => self
                    .mark_session_memory_contribution_polluted(identity.session_id)
                    .await
                    .map(|_| ())
                    .map_err(|error| error.to_string()),
                Ok(false) => Ok(()),
                Err(error) => Err(error),
            };
            if let Err(error) = pollution {
                log::warn!(
                    "Agent memory contribution pollution could not be recorded after tool output commit: {}",
                    bounded_diagnostic(error)
                );
            }
        }
        log::debug!(
            "agent_diag stage=tool.core.end session_id={} turn_id={} generation={} outcome=committed elapsed_ms={}",
            identity.session_id,
            identity.turn_id,
            identity.generation,
            started.elapsed().as_millis()
        );
        Ok(())
    }
}

/// The call as the tool receives it: its arguments through the kernel's
/// schema-guided pass (`1.0` and numeric strings to numbers, a null optional
/// to absent). History keeps the model's own arguments.
pub(super) fn normalized_call(
    call: &ModelToolCall,
    registration: &crate::AgentPlannedTool,
) -> ModelToolCall {
    let mut call = call.clone();
    // The router already constructed these arguments from a literal shell invocation.
    if call.name == "exec_command" && registration.model_spec.name == "apply_patch" {
        return call;
    }
    if call.arguments.is_object() {
        call.arguments = crate::tool_catalog::normalize_tool_arguments(
            &registration.model_spec.input_schema,
            &call.arguments,
        );
    }
    call
}
