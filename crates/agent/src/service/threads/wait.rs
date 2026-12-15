use std::time::Duration;

use super::*;
use futures_util::{stream::FuturesUnordered, StreamExt};
use hanafubuki_agent_app_server_protocol::threads::{ThreadOutcome, ThreadWait, WaitTarget};
use hanafubuki_agent_kernel::{AgentTurnId, AgentTurnPageRequest, MAXIMUM_WAKE_ANSWER_BYTES};

impl ThreadSessions {
    pub(crate) async fn wait(
        &self,
        access: ThreadAccess,
        targets: Vec<WaitTarget>,
        timeout: Duration,
        cancel: CancellationToken,
    ) -> Result<ThreadWait> {
        if targets.is_empty() {
            return Err(failed("Select at least one thread"));
        }
        let timeout_elapsed = tokio::time::sleep(timeout);
        tokio::pin!(timeout_elapsed);
        let mut baseline = None;
        loop {
            if cancel.is_cancelled() {
                return Err(AgentToolError::Cancelled);
            }
            // Subscribe before observing, including the first activation of
            // a session whose writer this runtime has not opened yet.
            let mut changes = targets
                .iter()
                .map(|t| {
                    let mut signal = self
                        .core
                        .subscribe_session_changes(AgentSessionId::new(t.thread_id));
                    async move {
                        let _ = signal.changed().await;
                    }
                })
                .collect::<FuturesUnordered<_>>();
            let mut feed = self.wakes.feed.subscribe();
            let mut deferred = self.wakes.subscribe_deferrals();
            let service = self.clone();
            let (scope, requests) = (access.clone(), targets.clone());
            let threads = self
                .blocking
                .run("observe shared threads", move || {
                    requests
                        .iter()
                        .map(|t| service.wait_view(&scope, t))
                        .collect::<Result<Vec<_>>>()
                })
                .await??;
            let cursors: Vec<_> = threads.iter().map(|v| v.cursor.clone()).collect();
            let ready = match &baseline {
                Some(previous) => previous != &cursors,
                None => targets
                    .iter()
                    .zip(&threads)
                    .any(|(t, v)| match &t.after_cursor {
                        Some(cursor) => cursor != &v.cursor,
                        None => attention(v),
                    }),
            };
            if timeout.is_zero() || ready {
                return Ok(ThreadWait {
                    threads,
                    timed_out: false,
                });
            }
            baseline = Some(cursors);
            tokio::select! {
                _=changes.next()=>{},
                _=feed.changed()=>{},
                _=deferred.changed()=>{},
                _=&mut timeout_elapsed=>return Ok(ThreadWait{threads,timed_out:true}),
                _=crate::plugins::wait_for_cancellation(cancel.clone())=>return Err(AgentToolError::Cancelled),
            }
        }
    }

    fn wait_view(&self, access: &ThreadAccess, target: &WaitTarget) -> Result<ThreadView> {
        let id = AgentSessionId::new(target.thread_id);
        let op = target.operation_id.as_deref();
        let observed = self.observe(access, id, op)?;
        let mut view = self.view(&observed, op)?;
        // The most recent answer may precede this message. Only the turn
        // that committed the wake item can ever supply its outcome.
        let turn = if op.is_some() {
            observed.receipt.and_then(|r| r.turn_id)
        } else {
            observed.turn_id
        };
        let Some(turn) = turn else { return Ok(view) };
        let current = Some(turn) == observed.turn_id;
        let phase = observed.summary.latest_turn_phase.filter(|_| current);
        let mut outcome = match phase {
            Some(AgentTurnPhase::Completed) => ThreadOutcome::Completed,
            Some(AgentTurnPhase::Failed) => ThreadOutcome::Failed,
            Some(AgentTurnPhase::Interrupted | AgentTurnPhase::Cancelled) => {
                ThreadOutcome::Interrupted
            }
            Some(_) => ThreadOutcome::Running,
            None => ThreadOutcome::Unknown,
        };
        if matches!(outcome, ThreadOutcome::Completed | ThreadOutcome::Unknown) {
            if let Some(text) = self.final_answer(id, turn)? {
                outcome = ThreadOutcome::Completed;
                if access.read {
                    let secrets = self.reader.thread_secrets().map_err(failed)?;
                    let mut answer = hanafubuki_agent_memory::redact_memory_text(&text, &secrets);
                    answer.truncate(answer.floor_char_boundary(MAXIMUM_WAKE_ANSWER_BYTES));
                    view.answer = Some(answer);
                }
            }
        }
        view.outcome = Some(outcome);
        Ok(view)
    }

    fn final_answer(&self, id: AgentSessionId, turn_id: AgentTurnId) -> Result<Option<String>> {
        let mut request = AgentTurnPageRequest {
            session_id: id,
            turn_id,
            page_size: hanafubuki_agent_kernel::AGENT_TRANSCRIPT_PAGE_SIZE_MAX,
            cursor: None,
            direction: AgentHistorySortDirection::Descending,
            through_revision: None,
        };
        loop {
            let page = self.core.read_turn_page(request.clone()).map_err(failed)?;
            for item in page.items {
                if let ConversationItem::AssistantMessage {
                    message_id, text, ..
                } = item.content
                {
                    if item.turn_final_answer_message_id == Some(message_id) {
                        return Ok(Some(text));
                    }
                }
            }
            let Some(older) = page.older_cursor else {
                return Ok(None);
            };
            request.cursor = Some(older);
            request.through_revision = Some(page.through_revision);
        }
    }
}

fn attention(view: &ThreadView) -> bool {
    match view.state {
        ThreadState::WaitingForApproval
        | ThreadState::WaitingForUser
        | ThreadState::Paused
        | ThreadState::Plan
        | ThreadState::WakeDisabled
        | ThreadState::Archived
        | ThreadState::HeldElsewhere
        | ThreadState::Offline
        | ThreadState::Unknown => true,
        _ => {
            view.receipt
                .as_ref()
                .is_some_and(|r| r.delivery == Delivery::Unknown)
                || view
                    .outcome
                    .is_some_and(|state| state != ThreadOutcome::Running)
                || (view.receipt.is_none() && view.state == ThreadState::Idle)
        }
    }
}
