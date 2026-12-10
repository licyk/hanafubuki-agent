//! The Agent's events of the session shown, onto what the chat widget
//! shows ([`TurnUpdate`]), and the sinks that bring them (and the Agent
//! slot's changes) into the app loop.

use std::sync::Arc;

#[cfg(test)]
use hanafubuki_agent::AgentStatusEventSink;
use hanafubuki_agent_session_types::{
    AgentEvent, AgentEventKind, AgentEventSink, AgentToolProgressUpdate, AgentTurnAccepted,
    AgentTurnTerminalReason,
};

use super::{AgentBridge, TurnUpdate};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TurnEnd {
    Completed,
    Interrupted,
    Failed(String),
}
use crate::app_event::{AppEvent, AppEventSender};

impl AgentBridge {
    /// Where a call's events go. A subagent this bridge follows has every
    /// event of its own from its journal, so a call's copies, which would
    /// show (and end) its turn twice, are dropped.
    pub(super) fn sink(&self) -> Arc<dyn AgentEventSink> {
        match self.following {
            Some(_) => Arc::new(DiscardSink),
            None => Arc::new(EventSink(self.app_event_tx.clone())),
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
        if Some(event.session_id) != self.session_id {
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
                if let Some(turn_id) = event.turn_id {
                    self.turn = Some(AgentTurnAccepted {
                        session_id: event.session_id,
                        turn_id,
                        generation: event.generation,
                    });
                    self.last_followed_start = Some(turn_id);
                    if let Some(input) = self.followed_inputs.remove(&turn_id) {
                        return Some(TurnUpdate::QueuedTurnStarted(input));
                    }
                }
                TurnUpdate::Started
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
            AgentEventKind::AssistantTextDelta { delta, .. } => TurnUpdate::MessageDelta(delta),
            AgentEventKind::AssistantMessageStarted {
                message_id, phase, ..
            } => TurnUpdate::AssistantPhase(
                message_id,
                phase == Some(hanafubuki_agent_session_types::AgentMessagePhase::FinalAnswer),
                false,
            ),
            AgentEventKind::AssistantMessageCompleted { message_id, phase } => {
                TurnUpdate::AssistantPhase(
                    message_id,
                    phase == Some(hanafubuki_agent_session_types::AgentMessagePhase::FinalAnswer),
                    true,
                )
            }
            AgentEventKind::ProposedPlanDelta { delta, .. } => TurnUpdate::PlanDelta(delta),
            AgentEventKind::ProposedPlanCompleted { .. } => TurnUpdate::PlanCompleted,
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
                    subject: presentation.subject,
                }
            }
            AgentEventKind::ToolCompleted { call_id, is_error } => {
                self.read_tool_display(event.session_id, event.turn_id, call_id.clone(), false);
                TurnUpdate::ToolCompleted { call_id, is_error }
            }
            // Only output names its call; a process the Agent reports itself
            // has none.
            AgentEventKind::ExecutionProgress {
                call_id: Some(call_id),
                update:
                    AgentToolProgressUpdate::ExecutionOutput {
                        text, truncated, ..
                    },
            } => TurnUpdate::ToolOutput {
                call_id,
                text,
                truncated,
            },
            AgentEventKind::ExecutionProgress {
                call_id: Some(call_id),
                update: AgentToolProgressUpdate::ExecutionStarted { status, .. },
            } => TurnUpdate::ToolExecution {
                call_id,
                status,
                exit_code: None,
            },
            AgentEventKind::ExecutionProgress {
                call_id: Some(call_id),
                update:
                    AgentToolProgressUpdate::ExecutionStatus {
                        status, exit_code, ..
                    },
            } => {
                if status.is_terminal() && !self.turn_running {
                    self.send_session_status();
                }
                TurnUpdate::ToolExecution {
                    call_id,
                    status,
                    exit_code,
                }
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
            AgentEventKind::HistoryCommitted { .. }
            | AgentEventKind::SessionTitleUpdated { .. } => return self.session_status(),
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
            } => {
                self.ended(TurnEnd::Completed);
                TurnUpdate::CompletedAnswer(id)
            }
            AgentEventKind::TurnCompleted { .. } => self.ended(TurnEnd::Completed),
            AgentEventKind::TurnCancelled {
                reason: AgentTurnTerminalReason::UserInterrupted,
            } => self.ended(TurnEnd::Interrupted),
            AgentEventKind::TurnCancelled { reason } => self.ended(TurnEnd::Failed(format!(
                "the turn was cancelled ({reason:?})"
            ))),
            AgentEventKind::TurnFailed { message, .. } => self.ended(TurnEnd::Failed(message)),
            // A background terminal's end changes what a waiting session
            // waits on.
            AgentEventKind::ExecutionProgress {
                update: AgentToolProgressUpdate::ExecutionStatus { status, .. },
                ..
            } if status.is_terminal() && !self.turn_running => return self.session_status(),
            _ => return None,
        };
        Some(update)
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
