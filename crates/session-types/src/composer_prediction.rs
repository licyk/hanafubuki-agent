use crate::{AgentGeneration, AgentSessionId, AgentTurnId};
use serde::{Deserialize, Serialize};

/// The exact completed turn and the presentation's editing epoch. The
/// presentation checks that it is still focused and untouched on delivery.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AgentComposerPredictionRequest {
    pub session_id: AgentSessionId,
    pub turn_id: AgentTurnId,
    pub generation: AgentGeneration,
    pub composer_epoch: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentComposerPrediction {
    pub request: AgentComposerPredictionRequest,
    pub candidates: Vec<String>,
}
