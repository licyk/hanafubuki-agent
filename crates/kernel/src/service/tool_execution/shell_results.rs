//! Keep a user command's result after the response to an already sent
//! request, even when the command finishes first.

use super::*;

impl AgentService {
    pub(super) async fn finish_inserted_shell(
        &self,
        identity: TurnIdentity,
        item: ConversationItem,
        finished: AgentEventKind,
        event_sink: &dyn AgentEventSink,
    ) -> Result<(), AgentError> {
        let cell = self.session(identity.session_id)?;
        let limits = self.inner.limits;
        let (staged, history, finished) = {
            let mut record = cell.lock_after_persistence().await?;
            validate_history_append(&record, std::slice::from_ref(&item), limits)?;
            let previous = record.rollback_state();
            let turn = exact_turn_mut(&mut record, identity)?;
            let history = if let Some(results) = &mut turn.shell_results {
                results.push(item);
                None
            } else {
                Some(commit_results(&mut record, identity, &[item], limits))
            };
            // The result replaces the live activity in a single checkpoint.
            let finished = record_event(&mut record, identity, finished, limits);
            (
                StagedPersistence::commit(&cell, &mut record, previous),
                history,
                finished,
            )
        };
        self.persist_staged(staged).await?;
        if let Some(event) = history {
            event_sink.emit(event);
        }
        event_sink.emit(finished);
        Ok(())
    }

    /// If no other input requires another request, keep the step open
    /// through the continuation hooks. Sealing and the last check share
    /// the same lock as command completion.
    pub(in crate::service) async fn settle_shell_results(
        &self,
        identity: TurnIdentity,
        seal: bool,
        event_sink: &dyn AgentEventSink,
    ) -> Result<bool, AgentError> {
        let cell = self.session(identity.session_id)?;
        let (staged, history) = {
            let mut record = cell.lock_after_persistence().await?;
            let turn = exact_turn_mut(&mut record, identity)?;
            if !turn
                .shell_results
                .as_ref()
                .is_some_and(|items| !items.is_empty())
            {
                if seal {
                    turn.shell_results = None;
                }
                return Ok(false);
            }
            let previous = record.rollback_state();
            let results = exact_turn_mut(&mut record, identity)?
                .shell_results
                .take()
                .unwrap_or_default();
            let history = commit_results(&mut record, identity, &results, self.inner.limits);
            (
                StagedPersistence::commit(&cell, &mut record, previous),
                history,
            )
        };
        self.persist_staged(staged).await?;
        event_sink.emit(history);
        Ok(true)
    }
}

fn commit_results(
    record: &mut SessionRecord,
    identity: TurnIdentity,
    items: &[ConversationItem],
    limits: AgentHardLimits,
) -> AgentEvent {
    let start_index = record.conversation.history.len();
    append_history(record, items);
    record_event(
        record,
        identity,
        AgentEventKind::HistoryCommitted {
            background_updates: Vec::new(),
            start_index,
            item_count: items.len(),
            usage: None,
            generation_millis: None,
            response_output_tokens: None,
        },
        limits,
    )
}
