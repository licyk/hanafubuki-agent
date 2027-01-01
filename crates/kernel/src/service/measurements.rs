//! Optional observations travel with staged conversation mutations. A
//! rolled-back response restores the active request, never a success row.
use super::*;
use crate::trajectory::{
    Measurement, RequestFailure, RequestSample, RequestUsage, RetryLink, RowStatus,
};
use hanafubuki_agent_model_api::ModelUsage;
use std::sync::OnceLock;

#[derive(Clone, Default)]
pub(super) struct Measurements {
    pub(super) pending: Vec<Measurement>,
    active: Option<Arc<Attempt>>,
    pub(super) compaction_start: Option<Instant>,
    pub(super) basis: Option<Arc<sampling::RequestBasis>>,
    previous_failure: Option<(Instant, RetryLink)>,
}

struct Attempt {
    sample: RequestSample,
    clock: Arc<OutputClock>,
}

impl Attempt {
    fn snapshot(&self) -> RequestSample {
        let mut sample = self.sample.clone();
        sample.first_output_ms = self.clock.first.get().copied();
        sample.last_output_ms = sample
            .first_output_ms
            .map(|_| self.clock.last.load(Ordering::Relaxed));
        sample.elapsed_ms = self.clock.elapsed.get().copied();
        sample
    }
}

impl Measurements {
    pub(super) fn finish_compaction(&mut self) {
        if let Some(started) = self.compaction_start.take() {
            self.pending.push(Measurement::CompactionElapsed(
                started.elapsed().as_millis() as u64,
            ));
        }
    }

    pub(super) fn compression(
        record: &mut SessionRecord,
        identity: TurnIdentity,
        fold: Option<crate::trajectory::CompressionFold>,
    ) {
        use crate::trajectory::{CompactionInfo, CompactionStage};
        let stage = if fold.is_some() {
            CompactionStage::Folded
        } else {
            CompactionStage::Fallback
        };
        let mut info = CompactionInfo::new(
            stage,
            &record.settings.config,
            record.runtime.context_window.window_id,
            now_millis_u64(),
        );
        info.turn = Some(identity.turn_id);
        info.fold = fold;
        record
            .conversation
            .measurements
            .pending
            .push(Measurement::Compaction(Box::new(info)));
    }
    pub(super) fn start(&mut self, mut sample: RequestSample) -> Arc<OutputClock> {
        if let Some((when, mut retry)) = self.previous_failure.take() {
            retry.wait_ms = when.elapsed().as_millis() as u64;
            retry.step_offset_ms = retry
                .step_offset_ms
                .filter(|_| retry.step == sample.step)
                .map(|elapsed| elapsed.saturating_add(retry.wait_ms));
            sample.retry = Some(retry);
        }
        let clock = Arc::new(OutputClock::start());
        self.active = Some(Arc::new(Attempt {
            sample,
            clock: clock.clone(),
        }));
        clock
    }

    pub(super) fn retrying(&self) -> bool {
        self.previous_failure.is_some()
    }

    pub(super) fn live(&self) -> Option<Box<RequestSample>> {
        self.active
            .as_ref()
            .map(|active| Box::new(active.snapshot()))
    }

    fn fail(&mut self, reason: RequestFailure) {
        let Some(active) = self.active.take() else {
            return;
        };
        let mut sample = active.snapshot();
        sample
            .elapsed_ms
            .get_or_insert_with(|| active.clock.start.elapsed().as_millis() as u64);
        sample.failure = Some(reason);
        sample.status = Some(if reason == RequestFailure::Cancelled {
            RowStatus::Cancelled
        } else {
            RowStatus::Failed
        });
        if let Some(attempt) = sample.attempt {
            self.previous_failure = Some((
                Instant::now(),
                RetryLink {
                    step: sample.step,
                    attempt,
                    reason,
                    wait_ms: 0,
                    step_offset_ms: sample.elapsed_ms.map(|elapsed| {
                        elapsed.saturating_add(
                            sample
                                .retry
                                .and_then(|r| r.step_offset_ms)
                                .unwrap_or_default(),
                        )
                    }),
                },
            ));
        }
        self.pending.push(Measurement::Request(Box::new(sample)));
    }

    pub(super) fn end_turn(&mut self, phase: crate::AgentTurnPhase) {
        self.fail(if phase == crate::AgentTurnPhase::Cancelled {
            RequestFailure::Cancelled
        } else {
            RequestFailure::Unknown
        });
        self.previous_failure = None;
    }

    pub(super) fn complete(
        &mut self,
        response: &ResponseUsage,
        usage: Option<crate::AgentModelUsage>,
    ) {
        let Some(sample) = self.active.take() else {
            return;
        };
        let mut sample = sample.snapshot();
        sample.status = Some(if response.incomplete {
            RowStatus::Incomplete
        } else {
            RowStatus::Completed
        });
        sample.reported = response.reported.map(|u| RequestUsage {
            input: u.input_tokens,
            output: u.output_tokens,
            cache_read: u.cache_read_tokens,
            cache_write: u.cache_write_tokens,
        });
        sample.estimated_output = Some(response.estimated_output);
        sample.cumulative_input = usage.map(|u| u.cumulative_input_tokens);
        sample.cumulative_output = usage.map(|u| u.cumulative_output_tokens);
        self.pending.push(Measurement::Request(Box::new(sample)));
    }
}

pub(super) struct ResponseUsage {
    pub(super) reported: Option<ModelUsage>,
    pub(super) estimated_input: u64,
    pub(super) estimated_output: u64,
    pub(super) incomplete: bool,
    pub(super) generation_millis: Option<u64>,
    pub(super) response_output_tokens: Option<u64>,
}

pub(super) struct OutputClock {
    start: Instant,
    first: OnceLock<u64>,
    last: AtomicU64,
    elapsed: OnceLock<u64>,
}

impl OutputClock {
    pub(super) fn start() -> Self {
        Self {
            start: Instant::now(),
            first: OnceLock::new(),
            last: AtomicU64::new(0),
            elapsed: OnceLock::new(),
        }
    }

    pub(super) fn observe(&self, event: &ModelEvent) {
        match event {
            ModelEvent::AssistantTextDelta { delta, .. }
            | ModelEvent::ReasoningDelta { delta, .. }
            | ModelEvent::FreeformInputDelta { delta, .. }
            | ModelEvent::ToolArgumentsDelta { delta, .. }
                if !delta.is_empty() =>
            {
                let ms = self.start.elapsed().as_millis() as u64;
                self.last.store(ms, Ordering::Relaxed);
                self.first.get_or_init(|| ms);
            }
            ModelEvent::ResponseCompleted { .. } | ModelEvent::ResponseIncomplete { .. } => {
                self.elapsed
                    .get_or_init(|| self.start.elapsed().as_millis() as u64);
            }
            _ => {}
        }
    }
}

impl AgentService {
    /// An error after a durable response (e.g. in a tool) has no active
    /// request. Never rewrite the status or usage of the committed response.
    pub(super) async fn fail_request(&self, identity: TurnIdentity, error: &AgentError) {
        let Ok(cell) = self.session(identity.session_id) else {
            return;
        };
        let Ok(mut record) = cell.lock_after_persistence().await else {
            return;
        };
        let Ok(turn) = exact_turn_identity(&record, identity) else {
            return;
        };
        let reason = if turn.cancellation.is_cancelled() {
            RequestFailure::Cancelled
        } else {
            match error {
                AgentError::UnsupportedImageInput { .. } => RequestFailure::Image,
                AgentError::UnsupportedReasoning { .. } => RequestFailure::Reasoning,
                AgentError::UnsupportedToolEncoding { .. } => RequestFailure::ToolEncoding,
                AgentError::ProviderContextWindowExceeded { .. } => RequestFailure::ContextWindow,
                AgentError::ModelStreamInterrupted(_)
                | AgentError::ModelStreamInterruptedAfterResponseStarted { .. } => {
                    RequestFailure::Stream
                }
                AgentError::ModelRequestRetriesExhausted { .. } | AgentError::Model(_) => {
                    RequestFailure::Provider
                }
                AgentError::Cancelled => RequestFailure::Cancelled,
                AgentError::Persistence(_) => RequestFailure::Persistence,
                AgentError::Protocol(_) => RequestFailure::Protocol,
                AgentError::LimitExceeded {
                    resource: "model stream idle timeout seconds",
                    ..
                } => RequestFailure::Timeout,
                _ => RequestFailure::Unknown,
            }
        };
        record.conversation.measurements.fail(reason);
    }
}

/// The scheduler can finish a call before earlier calls have committed.
pub(super) struct ToolTiming {
    pub(super) start_ms: u64,
    pub(super) started: Instant,
    pub(super) finished: Instant,
    pub(super) rejected: bool,
}

impl ToolTiming {
    pub(super) fn measurement(
        self,
        identity: TurnIdentity,
        step: u32,
        item: &ConversationItem,
    ) -> Option<Measurement> {
        let ConversationItem::ToolOutput {
            call_id, output, ..
        } = item
        else {
            return None;
        };
        let status = if self.rejected {
            RowStatus::Rejected
        } else if output.is_error {
            RowStatus::Failed
        } else {
            RowStatus::Completed
        };
        Some(Measurement::Tool(crate::trajectory::ToolSample {
            turn: identity.turn_id,
            generation: identity.generation,
            step,
            call_id: call_id.clone(),
            started_ms: self.start_ms,
            elapsed_ms: self.finished.duration_since(self.started).as_millis() as u64,
            commit_wait_ms: self.finished.elapsed().as_millis() as u64,
            status,
        }))
    }
}
