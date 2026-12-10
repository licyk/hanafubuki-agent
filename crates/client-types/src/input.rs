use hanafubuki_agent_session_types::AgentTurnAccepted;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum AgentInputState {
    Queued,
    Submitting,
    Started { turn: AgentTurnAccepted },
    Failed { message: String },
    Cancelled,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AgentInputReceipt {
    pub id: String,
    pub state: AgentInputState,
}
