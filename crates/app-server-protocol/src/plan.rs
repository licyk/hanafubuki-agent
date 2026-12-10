//! Implement a committed proposal by its exact source revision.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PlanTarget {
    Current,
    Fresh,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ImplementPlanParams {
    pub session_id: u64,
    pub generation: u64,
    pub revision: u64,
    pub message_id: u64,
    pub target: PlanTarget,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImplementPlanResult {
    pub session_id: u64,
    pub turn_id: String,
    pub generation: u64,
}
