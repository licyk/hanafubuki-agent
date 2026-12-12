//! Optional observations travel with staged conversation mutations. A
//! rolled-back response restores the active request, never a success row.
use super::*;
use crate::trajectory::{Measurement, RequestSample, RequestUsage, RowStatus};
use hanafubuki_agent_model_api::ModelUsage;

#[derive(Clone, Default)]
pub(super) struct Measurements {
    pub(super) pending: Vec<Measurement>,
    active: Option<Arc<RequestSample>>,
}

impl Measurements {
    pub(super) fn start(&mut self, sample: RequestSample) {
        self.active = Some(Arc::new(sample));
    }

    pub(super) fn live(&self) -> Option<Box<RequestSample>> {
        self.active.as_deref().cloned().map(Box::new)
    }

    pub(super) fn complete(
        &mut self,
        response: &ResponseUsage,
        usage: Option<crate::AgentModelUsage>,
    ) {
        let Some(sample) = self.active.take() else {
            return;
        };
        let mut sample = Arc::unwrap_or_clone(sample);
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
        if let Some(clock) = &response.clock {
            sample.first_output_ms = clock.first;
            sample.last_output_ms = clock.last;
            sample.elapsed_ms = clock.elapsed;
        }
        self.pending.push(Measurement::Request(Box::new(sample)));
    }
}

pub(super) struct ResponseUsage {
    pub(super) reported: Option<ModelUsage>,
    pub(super) estimated_input: u64,
    pub(super) estimated_output: u64,
    pub(super) incomplete: bool,
    pub(super) clock: Option<OutputClock>,
}

pub(super) struct OutputClock {
    start: Instant,
    first: Option<u64>,
    last: Option<u64>,
    elapsed: Option<u64>,
}

impl OutputClock {
    pub(super) fn start() -> Self {
        Self {
            start: Instant::now(),
            first: None,
            last: None,
            elapsed: None,
        }
    }

    pub(super) fn observe(&mut self, event: &ModelEvent) {
        match event {
            ModelEvent::AssistantTextDelta { delta, .. }
            | ModelEvent::ReasoningDelta { delta, .. }
            | ModelEvent::FreeformInputDelta { delta, .. }
                if !delta.is_empty() =>
            {
                let ms = self.start.elapsed().as_millis() as u64;
                self.first.get_or_insert(ms);
                self.last = Some(ms);
            }
            ModelEvent::ResponseCompleted { .. } | ModelEvent::ResponseIncomplete { .. } => {
                self.elapsed = Some(self.start.elapsed().as_millis() as u64);
            }
            _ => {}
        }
    }
}
