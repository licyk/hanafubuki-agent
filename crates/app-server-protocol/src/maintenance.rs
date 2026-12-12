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

/// The running server version comes from initialize. The executable on disk
/// may already be newer, even if this request did not replace it.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateDetails {
    pub latest_version: String,
    pub installed_version: Option<String>,
    pub executable: String,
    pub installation: String,
    pub release_notes: String,
    pub manual: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum CheckStatus {
    Passed,
    Failed,
    Skipped,
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct DiagnosticCheck {
    pub name: String,
    pub status: CheckStatus,
    pub detail: String,
}

#[derive(Debug, Default, Deserialize, Serialize)]
pub struct MaintenanceReport {
    /// Also used for copying the report and by clients predating structured results.
    pub output: String,
    pub code: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notice: Option<UpdateNotice>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update: Option<UpdateDetails>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub checks: Vec<DiagnosticCheck>,
}
