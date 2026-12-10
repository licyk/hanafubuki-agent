use crate::{AgentToolGeneration, AgentToolId, AgentToolProviderId};
use serde::{Deserialize, Serialize};
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentToolSelection {
    pub provider_id: AgentToolProviderId,
    pub tool_id: AgentToolId,
    pub generation: AgentToolGeneration,
}
