use serde::{Deserialize, Serialize};

pub use hanafubuki_agent_extension_types::{
    ActionArgument, ActionCatalog, ActionDescriptor, ActionId, ActionInput, ActionPlacement,
    ExtensionReport, ReportPage, ReportRow, StatusField,
};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ListExtensions {}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InvokeExtension {
    pub revision: u64,
    pub owner: String,
    pub local_id: String,
    pub session_id: Option<u64>,
    #[serde(default)]
    pub argument: ActionArgument,
}
