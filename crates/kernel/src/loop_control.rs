use std::collections::BTreeSet;

use hanafubuki_agent_model_api::ModelToolCall;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{AgentMessageId, AgentMessagePhase};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentFollowUpReason {
    ToolCalls,
    ProviderContinuation,
    PendingUserInput,
    HookContinuation,
    ContextRollover,
    RetryRecovery,
    /// Wake events were delivered at the step.
    BackgroundEvents,
}

/// Codex-compatible result of driving one model response stream.
///
/// Tool execution details remain private to the sampling driver. The outer
/// turn loop only needs to know whether another sample is required and which
/// durable assistant message is the latest terminal candidate.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SamplingRequestResult {
    pub needs_follow_up: bool,
    pub last_agent_message_id: Option<AgentMessageId>,
}

pub use hanafubuki_agent_session_types::{
    AgentNoProgressError, AgentNoProgressState, AgentProgressDigest,
};
pub fn sampling_progress_digest(
    assistant_messages: &[(Option<AgentMessagePhase>, String)],
    tool_calls: &[ModelToolCall],
    reasons: &BTreeSet<AgentFollowUpReason>,
) -> AgentProgressDigest {
    let mut hasher = Sha256::new();
    for (phase, message) in assistant_messages {
        hasher.update([match phase {
            Some(AgentMessagePhase::Commentary) => 1,
            Some(AgentMessagePhase::FinalAnswer) => 2,
            None => 0,
        }]);
        hasher.update(message.as_bytes());
    }
    for call in tool_calls {
        match &call.namespace {
            Some(namespace) => {
                hasher.update([1]);
                hasher.update((namespace.len() as u64).to_le_bytes());
                hasher.update(namespace.as_bytes());
            }
            None => hasher.update([0]),
        }
        hasher.update(call.name.as_bytes());
        hasher.update(call.arguments.to_string().as_bytes());
    }
    for reason in reasons {
        hasher.update([*reason as u8]);
    }
    AgentProgressDigest(hasher.finalize().into())
}

/// `digest` with the last wake event its follow-up delivered: events never
/// delivered before are progress, even after the same answer, so a stream
/// of them is never counted as stalled steps.
pub(crate) fn wake_progress_digest(
    digest: AgentProgressDigest,
    last_delivered: u64,
) -> AgentProgressDigest {
    let mut hasher = Sha256::new();
    hasher.update(digest.0);
    hasher.update(last_delivered.to_le_bytes());
    AgentProgressDigest(hasher.finalize().into())
}

#[cfg(test)]
mod tests;
