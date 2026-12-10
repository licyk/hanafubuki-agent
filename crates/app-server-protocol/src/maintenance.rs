//! Operations on the serving installation.
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum MaintenanceAction {
    Doctor,
    CheckUpdates,
    Update,
}

#[derive(Deserialize, Serialize)]
pub struct MaintenanceParams {
    pub action: MaintenanceAction,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct UpdateNotice {
    pub version: String,
    pub action: String,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct MaintenanceReport {
    pub output: String,
    pub code: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notice: Option<UpdateNotice>,
}
