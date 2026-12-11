use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionId {
    pub owner: String,
    pub local_id: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionCatalog {
    pub revision: u64,
    #[serde(deserialize_with = "read_actions")]
    pub actions: Vec<ActionDescriptor>,
}

// Newer servers may offer input or report types that this client cannot drive.
fn read_actions<'de, D: serde::Deserializer<'de>>(
    de: D,
) -> Result<Vec<ActionDescriptor>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Entry {
        Known(ActionDescriptor),
        Other(serde::de::IgnoredAny),
    }
    Ok(Vec::<Entry>::deserialize(de)?
        .into_iter()
        .filter_map(|entry| match entry {
            Entry::Known(action) => Some(action),
            Entry::Other(_) => None,
        })
        .collect())
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionDescriptor {
    pub id: ActionId,
    pub title: String,
    pub input: ActionInput,
    pub placements: Vec<ActionPlacement>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status_field: Option<StatusField>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub status_pages: Vec<ReportPage>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ActionInput {
    #[default]
    None,
    Text,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum StatusField {
    Model,
    CurrentDir,
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ActionPlacement {
    Status,
    Slash,
    Sidebar,
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ActionArgument {
    #[default]
    None,
    Text(String),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtensionReport {
    pub title: String,
    pub pages: Vec<ReportPage>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReportPage {
    pub title: String,
    pub rows: Vec<ReportRow>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReportRow {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub text: String,
}
