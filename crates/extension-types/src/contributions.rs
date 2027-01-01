use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::{ActionInput, ActionPlacement, StatusField, ToolGroupHint};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DynamicToolEffect {
    ReadOnly,
    #[default]
    Mutating,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DynamicToolExecution {
    ConcurrentRead,
    #[default]
    Exclusive,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DynamicToolRisk {
    Low,
    Medium,
    #[default]
    High,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DynamicToolSpec {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub input_schema: Map<String, Value>,
    #[serde(default)]
    pub effect: DynamicToolEffect,
    #[serde(default)]
    pub execution_class: DynamicToolExecution,
    #[serde(default)]
    pub risk_class: DynamicToolRisk,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_seconds: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<ToolGroupHint>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DynamicContextSectionSpec {
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slot: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order: Option<u16>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DynamicPromptSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slot: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DynamicHooksSpec {
    #[serde(default)]
    pub before_tool_use: bool,
    #[serde(default)]
    pub after_tool_use: bool,
    #[serde(default)]
    pub continuation: bool,
    #[serde(default)]
    pub approval: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DynamicActionSpec {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub input: ActionInput,
    #[serde(default)]
    pub placements: Vec<ActionPlacement>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status_field: Option<StatusField>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContributionSnapshot {
    #[serde(default)]
    pub tools: Vec<DynamicToolSpec>,
    #[serde(default)]
    pub context_sections: Vec<DynamicContextSectionSpec>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<DynamicPromptSpec>,
    #[serde(default)]
    pub hooks: DynamicHooksSpec,
    #[serde(default)]
    pub actions: Vec<DynamicActionSpec>,
    #[serde(default)]
    pub observers: Vec<String>,
}
