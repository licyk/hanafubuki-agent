use serde::{Deserialize, Serialize};

/// Semantic categories supported by compact tool-call renderers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ToolGroupHint {
    Exploration,
    Commands,
    Pages,
    Web,
    #[serde(other)]
    Unknown,
}
