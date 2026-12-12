use crate::{
    AgentContextWindowId, AgentGeneration, AgentModelUsage, AgentSessionConfig, AgentTurnId,
    AgentUsageSource,
};
use serde::{Deserialize, Serialize};

/// Counters from a single response. Cache reads and writes are included in input.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RequestUsage {
    pub input: u64,
    pub output: u64,
    pub cache_read: Option<u64>,
    pub cache_write: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RequestSample {
    pub turn: AgentTurnId,
    pub generation: AgentGeneration,
    pub step: u32,
    /// Older records identify a response, not its attempt number.
    pub attempt: Option<u32>,
    pub provider: String,
    pub model: String,
    pub window: AgentContextWindowId,
    pub capacity: Option<u64>,
    pub bytes_per_token_millis: u32,
    pub reported: Option<RequestUsage>,
    pub estimated_input: Option<u64>,
    pub estimated_output: Option<u64>,
    pub cumulative_input: Option<u64>,
    pub cumulative_output: Option<u64>,
}

impl RequestSample {
    pub fn new(
        turn: AgentTurnId,
        generation: AgentGeneration,
        step: u32,
        config: &AgentSessionConfig,
        window: AgentContextWindowId,
    ) -> Self {
        Self {
            turn,
            generation,
            step,
            attempt: None,
            provider: config.provider_id.clone(),
            model: config.model.clone(),
            window,
            capacity: config.context_window_tokens,
            bytes_per_token_millis: (config.bytes_per_token() * 1000.).round() as u32,
            reported: None,
            estimated_input: None,
            estimated_output: None,
            cumulative_input: None,
            cumulative_output: None,
        }
    }

    pub fn input(&self) -> Option<u64> {
        self.reported.map(|u| u.input).or(self.estimated_input)
    }

    pub fn comparable(&self, previous: &Self) -> bool {
        self.window == previous.window
            && self.model == previous.model
            && self.provider == previous.provider
            && self.bytes_per_token_millis == previous.bytes_per_token_millis
    }

    pub(super) fn historical_usage(&mut self, usage: AgentModelUsage) {
        self.cumulative_input = Some(usage.cumulative_input_tokens);
        self.cumulative_output = Some(usage.cumulative_output_tokens);
        match usage.source {
            AgentUsageSource::ProviderReported => {
                self.reported = Some(RequestUsage {
                    input: usage.last_response_input_tokens,
                    output: usage.last_response_output_tokens,
                    cache_read: usage.last_response_cache_read_tokens,
                    cache_write: usage.last_response_cache_write_tokens,
                });
                self.estimated_input = usage.context_estimated_tokens;
            }
            AgentUsageSource::Estimated => {
                self.estimated_input = Some(usage.last_response_input_tokens);
                self.estimated_output = Some(usage.last_response_output_tokens);
            }
        }
    }
}
