use serde::{Deserialize, Serialize};

use crate::AgentMemoryError;

pub const MEMORY_CITATION_OPEN: &str = "<oai-mem-citation>";
pub const MEMORY_CITATION_CLOSE: &str = "</oai-mem-citation>";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentMemoryCitation {
    pub resource_id: String,
    pub start_line: Option<usize>,
    pub end_line: Option<usize>,
    pub note: String,
    pub source_session_ids: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedMemoryCitations {
    pub visible_text: String,
    pub citations: Vec<AgentMemoryCitation>,
}

/// Parses only one complete citation block at the very end. Malformed blocks
/// remain visible so a parser failure can never silently remove an answer.
pub fn parse_memory_citations(text: &str) -> Result<ParsedMemoryCitations, AgentMemoryError> {
    let trimmed = text.trim_end();
    if !trimmed.ends_with(MEMORY_CITATION_CLOSE) {
        return Ok(ParsedMemoryCitations {
            visible_text: text.to_string(),
            citations: Vec::new(),
        });
    }
    let Some(start) = trimmed.rfind(MEMORY_CITATION_OPEN) else {
        return Ok(ParsedMemoryCitations {
            visible_text: text.to_string(),
            citations: Vec::new(),
        });
    };
    let payload_start = start + MEMORY_CITATION_OPEN.len();
    let payload_end = trimmed.len() - MEMORY_CITATION_CLOSE.len();
    let payload = &trimmed[payload_start..payload_end];
    let block = |open: &str, close: &str| {
        payload
            .split_once(open)?
            .1
            .split_once(close)
            .map(|(body, _)| body)
    };
    let ids: Vec<String> = block("<rollout_ids>", "</rollout_ids>")
        .or_else(|| block("<thread_ids>", "</thread_ids>"))
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect();
    let citations: Vec<_> = block("<citation_entries>", "</citation_entries>")
        .unwrap_or_default()
        .lines()
        .filter_map(|line| {
            let (location, note) = line.trim().rsplit_once("|note=[")?;
            let (path, range) = location.rsplit_once(':')?;
            let (first, last) = range.split_once('-')?;
            Some(AgentMemoryCitation {
                resource_id: path.trim().into(),
                start_line: Some(first.trim().parse().ok()?),
                end_line: Some(last.trim().parse().ok()?),
                note: note.strip_suffix(']')?.trim().into(),
                source_session_ids: ids.clone(),
            })
        })
        .collect();
    if citations.is_empty() {
        return Ok(ParsedMemoryCitations {
            visible_text: text.into(),
            citations,
        });
    }
    Ok(ParsedMemoryCitations {
        visible_text: trimmed[..start].trim_end().to_string(),
        citations,
    })
}
