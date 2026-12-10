// Modified from OpenAI Codex cf3ff1530d82 (Apache-2.0).

//! Workspace files mentioned by transcript items, resolved on the machine that owns the session.
use crate::{AgentApplicationService, AgentRevision, AgentTranscriptPageRequest, ConversationItem};
use hanafubuki_agent_foundation::file_links::{document_link, FileLocation};
use pulldown_cmark::{Event, Parser, Tag};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentFileReference {
    pub path: PathBuf,
    pub label: String,
    pub location: Option<FileLocation>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentItemFileReferences {
    pub source_session_id: u64,
    pub item_id: u64,
    pub item_revision: u64,
    pub files: Vec<AgentFileReference>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentFileReferencePage {
    pub items: Vec<AgentItemFileReferences>,
    pub older_cursor: Option<String>,
    pub through_revision: AgentRevision,
}

impl AgentApplicationService {
    pub fn file_references(
        &self,
        request: AgentTranscriptPageRequest,
    ) -> Result<AgentFileReferencePage, String> {
        let roots = self.session_workspace_roots(request.session_id)?;
        let page = self
            .read_transcript_page(request)
            .map_err(|e| e.to_string())?;
        let items = page
            .items
            .into_iter()
            .map(|item| AgentItemFileReferences {
                source_session_id: item.source_session_id.value(),
                item_id: item.item_id.value(),
                item_revision: item.item_revision,
                files: references(item.content, roots.primary()),
            })
            .collect();
        Ok(AgentFileReferencePage {
            items,
            older_cursor: page.older_cursor,
            through_revision: page.through_revision,
        })
    }
}

fn references(item: ConversationItem, root: &Path) -> Vec<AgentFileReference> {
    let mut entries = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut record = |path: String, location| {
        let path = if let Some(suffix) = path.strip_prefix("~/") {
            let Some(home) = std::env::home_dir() else {
                return;
            };
            home.join(suffix)
        } else {
            root.join(path)
        };
        let Ok(path) = crate::normalize_path(path) else {
            return;
        };
        if seen.insert(crate::PathKey::of(&path)) {
            let label = crate::relative_below(&path, root)
                .unwrap_or_else(|| path.clone())
                .to_string_lossy()
                .into_owned();
            entries.push(AgentFileReference {
                path,
                label,
                location,
            });
        }
    };
    match item {
        ConversationItem::ToolCall {
            name,
            namespace,
            arguments,
            ..
        } => {
            if namespace.is_none() && name == "apply_patch" {
                if let Some(patch) = arguments
                    .as_str()
                    .or_else(|| arguments.get("patch").and_then(|v| v.as_str()))
                {
                    for file in hanafubuki_agent_workspace_fs::preview_patch(patch).files {
                        if file.operation != crate::PatchPreviewOperation::Delete {
                            record(file.moved_to.unwrap_or(file.path), None);
                        }
                    }
                }
            }
            for key in ["path", "file_path", "file", "destination", "source"] {
                if let Some(path) = arguments.get(key).and_then(|v| v.as_str()) {
                    record(path.to_string(), None);
                }
            }
        }
        ConversationItem::AssistantMessage { text, .. }
        | ConversationItem::UserMessage { text, .. }
        | ConversationItem::SteeringMessage { text, .. }
        | ConversationItem::Reasoning { text, .. } => {
            for event in Parser::new(&text) {
                let target = match event {
                    Event::Start(Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. }) => {
                        document_link(&dest_url)
                    }
                    Event::Code(path)
                        if (path.contains('/')
                            || Path::new(path.as_ref()).extension().is_some())
                            && !path.contains(char::is_whitespace) =>
                    {
                        document_link(&path)
                    }
                    _ => None,
                };
                if let Some((path, location)) = target {
                    record(path, location)
                }
            }
        }
        _ => {}
    }
    entries
}

#[cfg(test)]
mod tests;
