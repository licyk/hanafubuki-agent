//! The Agent's events of the session shown, onto what the chat widget
//! shows ([`TurnUpdate`]), and the sinks that bring them (and the Agent
//! slot's changes) into the app loop.

use std::sync::Arc;

#[cfg(test)]
use hanafubuki_agent::AgentStatusEventSink;
use hanafubuki_agent_session_types::{
    AgentEvent, AgentEventKind, AgentEventSink, AgentExecutionActivityRef, AgentToolProgressUpdate,
    AgentTurnAccepted, AgentTurnTerminalReason,
};

use super::{AgentBridge, ReviewEnd, TurnUpdate};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TurnEnd {
    Completed,
    Interrupted,
    Disconnected,
    ControlLost,
    Failed(String),
    NotStarted {
        error: String,
        draft: crate::user_message::UserMessage,
    },
}
use crate::app_event::{AppEvent, AppEventSender};

impl AgentBridge {
    /// When the Agent stopped (a kernel fault) during a turn or a review,
    /// their events and replies stop with it: they are told they failed.
    pub(crate) fn status_changed(&mut self) -> Option<TurnUpdate> {
        if !(self.turn_running || self.review_running()) {
            return None;
        }
        let message = self.backend.stopped_reason()?;
        if self.backend.is_remote() {
            return self.reply(super::AgentReply::ConnectionLost);
        }
        if self.review_running() {
            return self.review_ended(ReviewEnd::Failed(message));
        }
        Some(self.ended(TurnEnd::Failed(message)))
    }

    fn ended(&mut self, end: TurnEnd) -> TurnUpdate {
        self.admitting = None;
        self.local_start = None;
        self.turn = None;
        self.turn_running = false;
        self.send_session_status();
        self.reshow_child_requests();
        TurnUpdate::Ended(end)
    }

    /// Where a call's events go. A subagent this bridge follows has every
    /// event of its own from its journal, so a call's copies, which would
    /// show (and end) its turn twice, are dropped.
    pub(super) fn sink(&self) -> Arc<dyn AgentEventSink> {
        match self.following {
            Some(_) => Arc::new(DiscardSink),
            None => Arc::new(EventSink(self.app_event_tx.unqueued())),
        }
    }

    fn observe_session_event(&mut self, event: &AgentEvent) {
        self.denials.observe(event.session_id, &event.kind);
        self.adopt_followed_turn(&event.kind, event.turn_id);
        if let AgentEventKind::CompactionUpdated { compaction } = &event.kind {
            if compaction.status.is_terminal() {
                self.retry_missed_wake();
            }
        }
        // The turn's events can arrive before the reply that accepted it.
        if let (None, Some(turn_id), true) = (self.turn, event.turn_id, self.turn_running) {
            self.turn = Some(AgentTurnAccepted {
                session_id: event.session_id,
                turn_id,
                generation: event.generation,
            });
        }
    }

    /// What the chat widget makes of one of the Agent's events, if anything.
    pub(crate) fn event(&mut self, event: AgentEvent) -> Option<TurnUpdate> {
        if Some(event.session_id) != self.session_id || !self.replay.accepts(&event) {
            return None;
        }
        if self.watch_only
            && matches!(
                event.kind,
                AgentEventKind::ApprovalRequested { .. }
                    | AgentEventKind::UserInputRequested { .. }
                    | AgentEventKind::AsyncQuestionsAsked { .. }
            )
        {
            return None;
        }
        self.observe_session_event(&event);
        if let Some(work) = super::WorkSnapshot::from_event(&event.kind) {
            self.send_session_status();
            return Some(TurnUpdate::Work(work));
        }
        let update = match event.kind {
            AgentEventKind::TurnStarted { .. } => {
                self.turn_running = true;
                let mut local = false;
                if let Some(turn_id) = event.turn_id {
                    self.turn = Some(AgentTurnAccepted {
                        session_id: event.session_id,
                        turn_id,
                        generation: event.generation,
                    });
                    local = self.local_start.is_some_and(|turn| turn.turn_id == turn_id);
                    self.last_followed_start = Some(turn_id);
                    if let Some(input) = self.followed_inputs.remove(&turn_id) {
                        return Some(TurnUpdate::QueuedTurnStarted(input));
                    }
                }
                if !local && self.session_id == Some(event.session_id) {
                    self.read_latest_prompts(event.session_id);
                }
                self.turn.map_or(TurnUpdate::Started, TurnUpdate::Admitted)
            }
            AgentEventKind::ReasoningStarted { reasoning_id, .. } => {
                TurnUpdate::ReasoningStarted(reasoning_id)
            }
            AgentEventKind::ReasoningDelta {
                reasoning_id,
                delta,
            } => TurnUpdate::ReasoningDelta {
                reasoning_id,
                delta,
            },
            AgentEventKind::ReasoningCompleted {
                reasoning_id,
                duration_millis,
            } => TurnUpdate::ReasoningCompleted {
                reasoning_id,
                duration_millis,
            },
            AgentEventKind::ReasoningUpdated { reasoning } => TurnUpdate::Reasoning(reasoning),
            AgentEventKind::AssistantTextDelta { message_id, delta } => {
                TurnUpdate::MessageDelta(message_id, delta)
            }
            AgentEventKind::AssistantMessageCompleted { message_id, .. } => {
                TurnUpdate::MessageCompleted(message_id)
            }
            AgentEventKind::ProposedPlanDelta {
                message_id, delta, ..
            } => TurnUpdate::PlanDelta(message_id, delta),
            AgentEventKind::ProposedPlanCompleted { message_id } => {
                TurnUpdate::PlanCompleted(message_id)
            }
            AgentEventKind::ToolInputPreview {
                call_id,
                display: hanafubuki_agent_contracts::AgentToolDisplay::Patch { preview },
            } => TurnUpdate::PatchPreview {
                call_id: call_id.clone(),
                preview,
            },
            AgentEventKind::ToolStarted {
                call_id,
                name,
                presentation,
            } => {
                if name == "exec_command"
                    && presentation
                        .subject
                        .as_deref()
                        .is_some_and(|s| s.ends_with('…'))
                {
                    self.read_tool_display(event.session_id, event.turn_id, call_id.clone(), true);
                }
                TurnUpdate::ToolStarted {
                    user_shell: presentation.action.as_str() == "user_shell_command",
                    call_id,
                    name,
                    group: presentation.group,
                    subject: presentation.subject,
                }
            }
            AgentEventKind::ToolExecutionFinished { call_id, is_error } => {
                TurnUpdate::ToolExecutionFinished { call_id, is_error }
            }
            AgentEventKind::ToolCompleted { call_id, is_error } => {
                self.read_tool_display(event.session_id, event.turn_id, call_id.clone(), false);
                TurnUpdate::ToolCompleted { call_id, is_error }
            }
            AgentEventKind::ExecutionProgress { call_id, update } => {
                return self.execution_progress(
                    call_id,
                    update,
                    event.activity.and_then(|a| a.execution),
                );
            }
            AgentEventKind::ApprovalRequested { request } => TurnUpdate::ApprovalRequested(request),
            AgentEventKind::ApprovalResolved { request_id, .. } => {
                TurnUpdate::ApprovalResolved(request_id)
            }
            AgentEventKind::AsyncQuestionsAsked { call_id, questions } => {
                TurnUpdate::AsyncQuestions(call_id, questions)
            }
            AgentEventKind::UserInputRequested { request } => {
                TurnUpdate::UserInputRequested(request)
            }
            AgentEventKind::UserInputResolved { resolution } => {
                TurnUpdate::UserInputResolved(resolution.request_id)
            }
            AgentEventKind::TaskPlanUpdated { .. } => {
                self.send_session_status();
                return None;
            }
            AgentEventKind::SteeringConsumed {
                through_sequence,
                answered_questions,
                ..
            } => TurnUpdate::SteeringConsumed(through_sequence.value(), answered_questions),
            AgentEventKind::ContextCompressionFailed { message } => {
                TurnUpdate::CompressionFailed(message)
            }
            AgentEventKind::ModelContextWindowLearned { tokens, .. } => {
                self.send_session_status();
                TurnUpdate::ContextWindowLearned(tokens)
            }
            // The `compress` call's cell shows the fold, and the commit's
            // `HistoryCommitted` already refreshed the status line.
            AgentEventKind::ContextCompressed { .. } => return None,
            AgentEventKind::HistoryCommitted {
                background_updates,
                response_output_tokens,
                generation_millis,
                ..
            } => {
                self.send_session_status();
                let speed = response_output_tokens.zip(generation_millis).map(
                    |(tokens, generation_millis)| TurnUpdate::TokenSpeed {
                        tokens,
                        generation_millis,
                    },
                );
                if background_updates.is_empty() {
                    return speed;
                }
                if let Some(speed) = speed {
                    self.app_event_tx
                        .send(AppEvent::AgentReply(super::AgentReply::Update(Box::new(
                            speed,
                        ))));
                }
                TurnUpdate::BackgroundUpdates(background_updates)
            }
            AgentEventKind::SessionTitleUpdated { .. } => {
                self.send_session_status();
                return None;
            }
            AgentEventKind::SessionGoalUpdated { goal } => return self.goal_updated(goal),
            AgentEventKind::ModelRetryScheduled {
                current_retry,
                maximum_retries,
                reason,
                ..
            } => TurnUpdate::Retry(format!(
                "Reconnecting {current_retry}/{maximum_retries}: {reason}"
            )),
            AgentEventKind::TurnCompleted {
                final_answer_message_id: Some(id),
                timing,
            } => {
                self.ended(TurnEnd::Completed);
                TurnUpdate::CompletedAnswer(id, timing)
            }
            AgentEventKind::TurnCompleted { .. } => self.ended(TurnEnd::Completed),
            AgentEventKind::TurnCancelled {
                reason: AgentTurnTerminalReason::UserInterrupted,
            } => self.ended(TurnEnd::Interrupted),
            AgentEventKind::TurnCancelled { reason } => self.ended(TurnEnd::Failed(format!(
                "the turn was cancelled ({reason:?})"
            ))),
            AgentEventKind::TurnFailed { message, .. } => self.ended(TurnEnd::Failed(message)),
            _ => return None,
        };
        Some(update)
    }

    fn execution_progress(
        &mut self,
        call_id: Option<String>,
        update: AgentToolProgressUpdate,
        execution: Option<AgentExecutionActivityRef>,
    ) -> Option<TurnUpdate> {
        let (call_id, status, exit_code) = match update {
            AgentToolProgressUpdate::ExecutionOutput {
                text, truncated, ..
            } => {
                return Some(TurnUpdate::ToolOutput {
                    call_id: call_id?,
                    text,
                    truncated,
                });
            }
            AgentToolProgressUpdate::ExecutionStarted { status, .. } => (call_id?, status, None),
            AgentToolProgressUpdate::ExecutionStatus {
                status, exit_code, ..
            } => {
                let origin = execution.and_then(|e| e.initiating_call_id).or(call_id);
                if status.is_terminal() && !self.turn_running {
                    self.send_session_status();
                }
                (origin?, status, exit_code)
            }
            AgentToolProgressUpdate::ExecutionDisposed { .. } => {
                // A stdin poll reports disposal under its own call ID. The
                // execution snapshot names the command and its actual result.
                let execution = execution.filter(|e| e.status.is_terminal())?;
                (
                    execution.initiating_call_id?,
                    execution.status,
                    execution.exit_code,
                )
            }
            AgentToolProgressUpdate::ExecutionCleanupFailed { .. } => return None,
        };
        Some(TurnUpdate::ToolExecution {
            call_id,
            status,
            exit_code,
        })
    }
}

/// The Agent's events into the app loop: `emit` must not block.
pub(super) struct EventSink(pub(super) AppEventSender);

impl AgentEventSink for EventSink {
    fn emit(&self, event: AgentEvent) {
        self.0.send(AppEvent::Agent(Box::new(event)));
    }
}

pub(super) struct DiscardSink;

impl AgentEventSink for DiscardSink {
    fn emit(&self, _event: AgentEvent) {}
}

/// The Agent slot's changes into the app loop.
#[cfg(test)]
pub(crate) struct StatusSink(pub(crate) AppEventSender);

#[cfg(test)]
impl AgentStatusEventSink for StatusSink {
    fn status_changed(&self) {
        self.0.send(AppEvent::AgentStatusChanged);
    }
}
