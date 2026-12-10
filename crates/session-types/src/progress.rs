use serde::{Deserialize, Serialize};
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct AgentProgressDigest(pub [u8; 32]);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentNoProgressState {
    pub last_digest: Option<AgentProgressDigest>,
    pub consecutive_stalled_steps: u32,
}

impl AgentNoProgressState {
    pub fn observe_follow_up(
        &mut self,
        digest: AgentProgressDigest,
        maximum_consecutive_stalled_steps: u32,
    ) -> Result<(), AgentNoProgressError> {
        if self.last_digest == Some(digest) {
            self.consecutive_stalled_steps = self
                .consecutive_stalled_steps
                .checked_add(1)
                .ok_or(AgentNoProgressError::CounterOverflow)?;
        } else {
            self.last_digest = Some(digest);
            self.consecutive_stalled_steps = 0;
        }
        if self.consecutive_stalled_steps >= maximum_consecutive_stalled_steps {
            return Err(AgentNoProgressError::Exhausted {
                consecutive_steps: self.consecutive_stalled_steps,
                limit: maximum_consecutive_stalled_steps,
            });
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentNoProgressError {
    CounterOverflow,
    Exhausted { consecutive_steps: u32, limit: u32 },
}
