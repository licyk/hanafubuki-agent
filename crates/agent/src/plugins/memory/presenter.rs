//! Readable memory resources, matches and notes, live and from history.

use hanafubuki_agent_contracts::{
    structured_output, AgentListingEntry, AgentListingEntryKind, AgentSearchMatch,
    AgentToolDisplay, AgentToolPresenter,
};

use hanafubuki_agent_tool_contracts::ToolOutput;
use serde_json::Value;

pub(super) struct MemoryPresenter;

impl AgentToolPresenter for MemoryPresenter {
    fn tools(&self) -> &[&'static str] {
        &[
            "memories__list",
            "memories__search",
            "memories__read",
            "memories__add_ad_hoc_note",
        ]
    }

    fn subject(&self, tool: &str, arguments: &Value) -> Option<String> {
        let key = match tool {
            "memories__search" => {
                return Some(
                    arguments
                        .get("queries")?
                        .as_array()?
                        .iter()
                        .filter_map(Value::as_str)
                        .collect::<Vec<_>>()
                        .join(", "),
                )
            }
            "memories__read" => "path",
            "memories__add_ad_hoc_note" => "filename",
            _ => return None,
        };
        arguments.get(key)?.as_str().map(str::to_string)
    }

    fn display(
        &self,
        tool: &str,
        arguments: &Value,
        output: &ToolOutput,
    ) -> Option<AgentToolDisplay> {
        if output.is_error {
            return None;
        }
        let value = structured_output(output)?;
        Some(match tool {
            "memories__list" => AgentToolDisplay::Listing {
                path: "memories".into(),
                entries: value
                    .get("entries")?
                    .as_array()?
                    .iter()
                    .filter_map(|value| {
                        Some(AgentListingEntry {
                            path: value.get("path")?.as_str()?.into(),
                            kind: if value.get("entry_type")?.as_str()? == "directory" {
                                AgentListingEntryKind::Directory
                            } else {
                                AgentListingEntryKind::File
                            },
                            size: None,
                        })
                    })
                    .collect(),
                truncated: value
                    .get("truncated")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            },
            "memories__search" => AgentToolDisplay::Search {
                query: self.subject(tool, arguments)?,
                path: None,
                matches: value
                    .get("matches")?
                    .as_array()?
                    .iter()
                    .filter_map(|m| {
                        Some(AgentSearchMatch {
                            path: m.get("path")?.as_str()?.into(),
                            line: m.get("match_line_number")?.as_u64()?,
                            text: m.get("content")?.as_str()?.into(),
                        })
                    })
                    .collect(),
                truncated: value
                    .get("truncated")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            },
            "memories__read" => AgentToolDisplay::FileRead {
                path: value.get("path")?.as_str()?.into(),
                start_line: Some(value.get("start_line_number")?.as_u64()?),
                text: value.get("content")?.as_str()?.into(),
                truncated: value.get("truncated")?.as_bool()?,
            },
            "memories__add_ad_hoc_note" => AgentToolDisplay::Text {
                text: format!(
                    "Memory note queued for consolidation: {}",
                    arguments.get("filename")?.as_str()?
                ),
            },
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests;
