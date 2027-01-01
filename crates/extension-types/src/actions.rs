use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{ViewBlock, ViewPage};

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

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionContinuation {
    pub continuation_token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selection: Option<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub form_values: BTreeMap<String, Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirmed: Option<bool>,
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NotifyLevel {
    #[default]
    Info,
    Warning,
    Error,
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SelectOption {
    pub label: String,
    pub value: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FormFieldKind {
    #[default]
    Text,
    Secret,
    Number,
    Boolean,
    Select,
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FormField {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub kind: FormFieldKind,
    #[serde(default)]
    pub required: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_value: Option<Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub options: Vec<SelectOption>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ActionOutcome {
    View {
        title: String,
        #[serde(default)]
        pages: Vec<ViewPage>,
    },
    Select {
        title: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        placeholder: Option<String>,
        #[serde(default)]
        items: Vec<SelectOption>,
        #[serde(rename = "continuationToken")]
        continuation_token: String,
    },
    Form {
        title: String,
        #[serde(default)]
        fields: Vec<FormField>,
        #[serde(
            default,
            rename = "submitLabel",
            skip_serializing_if = "Option::is_none"
        )]
        submit_label: Option<String>,
        #[serde(rename = "continuationToken")]
        continuation_token: String,
    },
    Confirm {
        title: String,
        message: String,
        #[serde(default)]
        danger: bool,
        #[serde(rename = "continuationToken")]
        continuation_token: String,
    },
    Notify {
        #[serde(default)]
        level: NotifyLevel,
        message: String,
    },
    #[serde(other)]
    Unknown,
}

impl From<ExtensionReport> for ActionOutcome {
    fn from(report: ExtensionReport) -> Self {
        Self::View {
            title: report.title,
            pages: report
                .pages
                .into_iter()
                .map(|page| ViewPage {
                    title: page.title,
                    blocks: vec![ViewBlock::Fields { rows: page.rows }],
                })
                .collect(),
        }
    }
}

impl ActionOutcome {
    /// Decodes a v2 tagged outcome or a legacy `{ title, pages: [{ title, rows }] }` report.
    pub fn from_wire(value: Value) -> Result<Self, serde_json::Error> {
        if value.get("kind").is_some() {
            serde_json::from_value(value)
        } else {
            let report: ExtensionReport = serde_json::from_value(value)?;
            Ok(report.into())
        }
    }

    /// Projects any outcome to a plain report for simple viewers and fallback paths.
    pub fn to_report_fallback(&self) -> ExtensionReport {
        match self {
            Self::View { title, pages } => ExtensionReport {
                title: title.clone(),
                pages: pages.iter().map(view_page_to_report_page).collect(),
            },
            Self::Select { title, items, .. } => ExtensionReport {
                title: title.clone(),
                pages: vec![ReportPage {
                    title: String::new(),
                    rows: items
                        .iter()
                        .map(|item| ReportRow {
                            label: Some(item.value.clone()),
                            text: item.label.clone(),
                        })
                        .collect(),
                }],
            },
            Self::Form { title, fields, .. } => ExtensionReport {
                title: title.clone(),
                pages: vec![ReportPage {
                    title: String::new(),
                    rows: fields
                        .iter()
                        .map(|field| ReportRow {
                            label: Some(field.label.clone()),
                            text: field.placeholder.clone().unwrap_or_default(),
                        })
                        .collect(),
                }],
            },
            Self::Confirm { title, message, .. } => ExtensionReport {
                title: title.clone(),
                pages: vec![ReportPage {
                    title: String::new(),
                    rows: vec![ReportRow {
                        label: None,
                        text: message.clone(),
                    }],
                }],
            },
            Self::Notify { message, .. } => ExtensionReport {
                title: String::new(),
                pages: vec![ReportPage {
                    title: String::new(),
                    rows: vec![ReportRow {
                        label: None,
                        text: message.clone(),
                    }],
                }],
            },
            Self::Unknown => ExtensionReport {
                title: String::new(),
                pages: Vec::new(),
            },
        }
    }
}

fn view_page_to_report_page(page: &ViewPage) -> ReportPage {
    let mut rows = Vec::new();
    for block in &page.blocks {
        match block {
            ViewBlock::Markdown { text } => {
                for line in text.lines() {
                    rows.push(ReportRow {
                        label: None,
                        text: line.to_string(),
                    });
                }
            }
            ViewBlock::Fields { rows: field_rows } => rows.extend(field_rows.iter().cloned()),
            ViewBlock::Table { headers, rows: tbl } => {
                if !headers.is_empty() {
                    rows.push(ReportRow {
                        label: None,
                        text: headers.join(" | "),
                    });
                }
                for row in tbl {
                    rows.push(ReportRow {
                        label: None,
                        text: row.join(" | "),
                    });
                }
            }
            ViewBlock::Code { language, code } => {
                rows.push(ReportRow {
                    label: language.clone(),
                    text: code.clone(),
                });
            }
            ViewBlock::Badges { items } => {
                let text = items
                    .iter()
                    .map(|item| format!("[{}]", item.label))
                    .collect::<Vec<_>>()
                    .join(" ");
                rows.push(ReportRow { label: None, text });
            }
            ViewBlock::Unknown => {}
        }
    }
    ReportPage {
        title: page.title.clone(),
        rows,
    }
}
