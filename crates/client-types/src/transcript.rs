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
    pub items: Vec<AgentTranscriptEntry>,
    pub older_cursor: Option<String>,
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
        message_id: hanafubuki_agent_session_types::AgentMessageId,
        phase: Option<hanafubuki_agent_session_types::AgentMessagePhase>,
    },
    TurnTiming {
        source: u64,
        turn: u64,
        timing: hanafubuki_agent_session_types::AgentTurnTiming,
    },
    /// A committed final answer, for the tool disclosure spanning this turn.
    FinalAnswer {
        message_id: hanafubuki_agent_session_types::AgentMessageId,
        source: u64,
        turn: u64,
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
