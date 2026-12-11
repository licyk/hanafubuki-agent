// Modified from OpenAI Codex cf3ff1530d82 (Apache-2.0).
use hanafubuki_agent_contracts::AgentRevision;
use hanafubuki_agent_contracts::AgentToolDisplay;
use hanafubuki_agent_foundation::file_links::FileLocation;
use hanafubuki_agent_session_types::AgentToolCallDisplay;
use hanafubuki_agent_session_types::PermissionReviewStatus;
use serde::Deserialize;
use serde::Serialize;
use std::path::PathBuf;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentFileReferencePage {
    pub items: Vec<AgentItemFileReferences>,
    pub older_cursor: Option<String>,
    pub through_revision: AgentRevision,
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
pub struct AgentFileReference {
    pub path: PathBuf,
    pub label: String,
    pub location: Option<FileLocation>,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentPresentedPage {
    #[serde(deserialize_with = "read_entries")]
    pub items: Vec<AgentTranscriptEntry>,
    #[serde(deserialize_with = "read_cursor")]
    pub older_cursor: Option<String>,
    #[serde(deserialize_with = "read_revision")]
    pub through_revision: AgentRevision,
}

/// One entry of a reopened session's transcript.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(
    tag = "type",
    content = "value",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum AgentTranscriptEntry {
    /// A message the person sent, with its images' names.
    User {
        text: String,
        images: Vec<String>,
        /// Whether it started its turn, rather than arriving while one ran.
        starts_turn: bool,
    },
    /// What the model thought, as Markdown, and for how long.
    Reasoning {
        turn: Option<(u64, u64)>,
        /// Its history item id, which names its entry.
        item_id: u64,
        text: String,
        duration_millis: u64,
        truncated: bool,
    },
    /// An assistant message's markdown.
    Assistant {
        text: String,
        turn: Option<(u64, u64)>,
        message_id: Option<hanafubuki_agent_session_types::AgentMessageId>,
        phase: Option<hanafubuki_agent_session_types::AgentMessagePhase>,
    },
    TurnTiming {
        source: u64,
        turn: u64,
        timing: hanafubuki_agent_session_types::AgentTurnTiming,
    },
    /// A committed final answer, for the tool disclosure spanning this turn.
    FinalAnswer {
        message_id: Option<hanafubuki_agent_session_types::AgentMessageId>,
        source: u64,
        turn: u64,
    },
    /// Local placeholder for an unsupported or malformed presentation entry.
    #[serde(skip_deserializing)]
    Unavailable {
        position: usize,
        kind: String,
    },
    /// A proposed plan's markdown.
    Plan(String),
    Tool {
        #[serde(default)]
        turn: Option<(u64, u64)>,
        call_id: String,
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        group: Option<hanafubuki_agent_contracts::extensions::ToolGroupHint>,
        subject: Option<String>,
        is_error: bool,
        /// What its output shows; `None` without an output.
        display: Option<AgentToolDisplay>,
    },
    /// A command the person typed (`!command`) and what it did.
    UserShellCommand {
        call_id: String,
        display: AgentToolCallDisplay,
    },
    /// What the session's background work reported, one line per event.
    BackgroundUpdates(Vec<String>),
    PermissionReview(AgentTranscriptReview),
    Compacted {
        item_id: u64,
        summary: String,
    },
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentTranscriptReview {
    pub review_id: String,
    pub action: String,
    pub status: PermissionReviewStatus,
    pub rationale: Option<String>,
    pub started_at: u64,
    pub completed_at: u64,
}

fn read_cursor<'de, D: serde::Deserializer<'de>>(input: D) -> Result<Option<String>, D::Error> {
    Option::deserialize(input)
        .map_err(|_| serde::de::Error::custom("invalid presented page cursor"))
}

fn read_revision<'de, D: serde::Deserializer<'de>>(input: D) -> Result<AgentRevision, D::Error> {
    AgentRevision::deserialize(input)
        .map_err(|_| serde::de::Error::custom("invalid presented page revision"))
}

fn read_entries<'de, D: serde::Deserializer<'de>>(
    input: D,
) -> Result<Vec<AgentTranscriptEntry>, D::Error> {
    use serde_json::Value;
    let entries = Vec::<Value>::deserialize(input)
        .map_err(|_| serde::de::Error::custom("expected presented page items"))?;
    Ok(entries
        .into_iter()
        .enumerate()
        .map(|(index, mut entry)| {
            if entry["type"] == "assistant" {
                if let Some(Value::String(text)) = entry
                    .get_mut("value")
                    .filter(|value| value.is_string())
                    .map(Value::take)
                {
                    return AgentTranscriptEntry::Assistant {
                        text,
                        turn: None,
                        message_id: None,
                        phase: None,
                    };
                }
            }
            // Report only a known tag. Unknown tag strings and serde errors can contain private text.
            let kind = [
                "assistant",
                "finalAnswer",
                "user",
                "reasoning",
                "turnTiming",
                "plan",
                "tool",
                "userShellCommand",
                "backgroundUpdates",
                "permissionReview",
                "compacted",
            ]
            .into_iter()
            .find(|tag| Some(*tag) == entry["type"].as_str())
            .unwrap_or("unknown");
            serde_json::from_value(entry).unwrap_or_else(|_| AgentTranscriptEntry::Unavailable {
                position: index + 1,
                kind: kind.to_owned(),
            })
        })
        .collect())
}
