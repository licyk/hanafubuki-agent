use super::*;

impl AgentService {
    /// Runs one call through the step's gate. The kernel's own tools and
    /// the plan's search hold it for the whole call; a plugin's handler
    /// takes it itself, since it lets go of it while it waits for an
    /// approval.
    pub(super) async fn execute_tool_call(
        &self,
        identity: TurnIdentity,
        call: &ModelToolCall,
        registration: &crate::AgentPlannedTool,
        runtime: &crate::ToolCallRuntime,
        cancellation: CancellationToken,
        event_sink: &dyn AgentEventSink,
    ) -> Result<AgentToolOutput, AgentError> {
        let class = registration.execution_class;
        let gated = match registration.binding {
            crate::AgentPlannedToolBinding::PlanSearch => {
                runtime
                    .dispatch(class, async {
                        self.execute_plan_search(call, runtime.catalog())
                    })
                    .await
            }
            crate::AgentPlannedToolBinding::PlanList => {
                runtime
                    .dispatch(class, async {
                        self.execute_plan_list(call, runtime.catalog())
                    })
                    .await
            }
            crate::AgentPlannedToolBinding::Handler => {
                return self
                    .execute_handler_tool_call(
                        identity,
                        call,
                        registration,
                        runtime,
                        cancellation,
                        event_sink,
                    )
                    .await;
            }
            crate::AgentPlannedToolBinding::Core(core_tool) => {
                runtime
                    .dispatch(
                        class,
                        self.execute_core_tool_call(
                            identity,
                            call,
                            core_tool,
                            cancellation,
                            event_sink,
                        ),
                    )
                    .await
            }
        };
        gated.map_err(|error| AgentError::Protocol(error.to_string()))?
    }

    /// Runs one of the kernel's own tools. They need no approval: each acts
    /// on the turn itself.
    async fn execute_core_tool_call(
        &self,
        identity: TurnIdentity,
        call: &ModelToolCall,
        core_tool: crate::AgentCoreTool,
        cancellation: CancellationToken,
        event_sink: &dyn AgentEventSink,
    ) -> Result<AgentToolOutput, AgentError> {
        if core_tool == crate::AgentCoreTool::UpdatePlan
            && self
                .session(identity.session_id)?
                .lock()?
                .settings
                .config
                .mode
                == crate::AgentSessionMode::Plan
        {
            return Ok(AgentToolOutput::model_visible_error(json!({
                "error": "update_plan tracks implementation progress. In Plan mode, present the proposal in <proposed_plan> instead."
            })));
        }
        let typed_call = match CoreToolCall::parse(core_tool, &call.arguments) {
            Ok(typed_call) => typed_call,
            Err(error) => {
                return Ok(AgentToolOutput::model_visible_error(
                    json!({ "error": bounded_diagnostic(error.to_string()) }),
                ));
            }
        };
        match typed_call {
            CoreToolCall::NewContext => self.request_new_context(identity).await,
            CoreToolCall::UpdatePlan(plan) => {
                self.update_task_plan(identity, plan, event_sink).await
            }
            CoreToolCall::Compression(tool) => {
                self.execute_compression_tool(identity, call, tool).await
            }
            CoreToolCall::AsyncQuestions(questions) => {
                let cell = self.session(identity.session_id)?;
                let event = {
                    let mut record = cell.lock_after_persistence().await?;
                    exact_turn_identity(&record, identity)?;
                    record_event(
                        &mut record,
                        identity,
                        AgentEventKind::AsyncQuestionsAsked {
                            call_id: call.call_id.clone(),
                            questions,
                        },
                        self.inner.limits,
                    )
                };
                event_sink.emit(event);
                Ok(AgentToolOutput::success(json!({"accepted": true})))
            }
            CoreToolCall::RequestUserInput(request) => {
                self.request_user_input(
                    identity,
                    call.call_id.clone(),
                    request,
                    cancellation,
                    event_sink,
                )
                .await
            }
        }
    }

    /// Runs a compression tool on the session as it stands. A tool that
    /// changes the state only reports here: it is applied when its output is
    /// committed ([`Self::finish_tool_call`]), against the state of that
    /// moment, so the state and its receipt land in one commit and two calls
    /// of one step apply in order. An export is written here, with the
    /// record's lock released, and its output is the one committed.
    async fn execute_compression_tool(
        &self,
        identity: TurnIdentity,
        call: &ModelToolCall,
        tool: crate::AgentCoreTool,
    ) -> Result<AgentToolOutput, AgentError> {
        let cell = self.session(identity.session_id)?;
        let guard = cell.lock_after_persistence().await?;
        exact_turn_identity(&guard, identity)?;
        let run = super::super::compression::compression_tool_output(
            &guard,
            tool,
            &call.call_id,
            &call.arguments,
            now_millis_u64(),
        );
        drop(guard);
        let output = match run.export {
            Some(export) => export.output(
                self.inner
                    .history_store
                    .write_session_export(identity.session_id, &export.file_name, export.body())
                    .map_err(|error| error.to_string()),
            ),
            None => run.output,
        };
        Ok(AgentToolOutput::typed(output))
    }
}
