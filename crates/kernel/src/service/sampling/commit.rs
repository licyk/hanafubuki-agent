use super::*;

impl AgentService {
    pub(super) async fn commit_sampling_response(
        &self,
        identity: TurnIdentity,
        items: &[ConversationItem],
        response: measurements::ResponseUsage,
        event_sink: &dyn AgentEventSink,
    ) -> Result<(), AgentError> {
        let (staged, event) = {
            let cell = self.session(identity.session_id)?;
            let mut guard = cell.lock_after_persistence().await?;
            let record = &mut *guard;
            let previous = record.rollback_state();
            exact_turn_mut(record, identity)?;
            validate_history_append(record, items, self.inner.limits)?;
            if let Some(reported) = &response.reported {
                record_reported_prompt(record, reported);
            }
            let usage_update = next_model_usage(
                record,
                response.reported,
                response.estimated_input,
                response.estimated_output,
            )?;
            if let Some(usage) = usage_update {
                let policy = record.settings.budget_policy;
                exact_turn_mut(record, identity)?
                    .budget_ledger
                    .record_model_usage(
                        usage.last_response_input_tokens,
                        usage.last_response_output_tokens,
                        policy,
                    )
                    .map_err(map_budget_error)?;
            }
            // A listing recorded while a commit was staged is taken here,
            // before the next step's compaction check, and the usage is
            // measured against the window taken.
            self.refresh_context_window(record);
            let usage_update = usage_update.map(|usage| AgentModelUsage {
                context_window_tokens: record.settings.config.context_window_tokens,
                ..usage
            });
            if let Some(usage) = usage_update {
                if record.runtime.context_window.prefill_input_tokens.is_none() {
                    record.runtime.context_window.prefill_input_tokens =
                        Some(usage.last_response_input_tokens);
                }
                record.runtime.usage = Some(usage);
            }
            record
                .conversation
                .measurements
                .complete(&response, usage_update);
            let start_index = record.conversation.history.len();
            append_history(record, items);
            let event = record_event(
                record,
                identity,
                AgentEventKind::HistoryCommitted {
                    background_updates: Vec::new(),
                    start_index,
                    item_count: items.len(),
                    usage: usage_update,
                    generation_millis: response.generation_millis,
                    response_output_tokens: response.response_output_tokens,
                },
                self.inner.limits,
            );
            (StagedPersistence::commit(&cell, record, previous), event)
        };
        self.persist_staged(staged).await?;
        event_sink.emit(event);
        Ok(())
    }
}
