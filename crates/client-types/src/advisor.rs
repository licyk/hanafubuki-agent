use hanafubuki_agent_model_api::ModelUsage;
use serde::Deserialize;
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdvisorAnswer {
    pub advice_id: String,
    pub provider: String,
    pub model: String,
    pub text: String,
    pub usage: Option<ModelUsage>,
    pub scout_usage: Option<ModelUsage>,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AdvisorSessionStatus {
    pub active: bool,
    pub consultations: usize,
    pub limit: Option<usize>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct AdvisorStats {
    pub total: usize,
    pub by_trigger: BTreeMap<AdvisorTrigger, usize>,
    pub adoption: BTreeMap<Adoption, usize>,
    pub validation: BTreeMap<Validation, usize>,
    pub malformed: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AdvisorTrigger {
    #[default]
    Manual,
    ExecutorRequested,
    RepeatedToolCall,
}

#[derive(Debug, Serialize, Deserialize, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "kebab-case")]
pub enum Adoption {
    Followed,
    NotFollowed,
    Unknown,
}

#[derive(Debug, Serialize, Deserialize, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "kebab-case")]
pub enum Validation {
    Passed,
    Failed,
    NotRun,
    Unknown,
}
