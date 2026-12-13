//! Read-only session analysis. Pages contain labels and measurements. A
//! selected row is read again under the same history boundary for its text.
mod changes;
mod compaction;
pub use changes::{CallChange, RequestChanges, RequestDifference, ToolFingerprint};
pub use compaction::{
    CompactionDecision, CompactionInfo, CompactionStage, CompressionFold, DecisionSource,
};
mod measurement;
pub(crate) use measurement::decode_measurements;
pub use measurement::{Measurement, ToolSample};
pub mod records;
mod request;
use crate::{
    AgentHistoryItemId, AgentHistorySortDirection, AgentRevision, AgentSessionId,
    AgentTranscriptPageRequest, AgentTurnId, AgentTurnPhase, AgentTurnTiming,
};
pub use request::{RequestFailure, RequestSample, RequestUsage, RetryLink};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TrajectoryPageRequest {
    pub history: AgentTranscriptPageRequest,
    pub search: Option<String>,
    /// The exclusive physical end of the leaf, including equal revisions.
    pub end_ordinal: Option<u64>,
    /// Inclusive start in the leaf for an incremental tail read. Earlier
    /// pages remain reachable using the returned cursor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_ordinal: Option<u64>,
}

impl TrajectoryPageRequest {
    pub fn latest(session_id: AgentSessionId, page_size: usize) -> Self {
        Self {
            history: AgentTranscriptPageRequest {
                session_id,
                page_size,
                direction: AgentHistorySortDirection::Descending,
                through_revision: None,
                cursor: None,
            },
            search: None,
            end_ordinal: None,
            from_ordinal: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrajectoryKey {
    pub source: AgentSessionId,
    pub ordinal: u64,
    pub position: usize,
}

// Only the client-supplied selector is strict. Returned keys can gain
// additional descriptive fields without breaking an older terminal.
#[derive(Deserialize)]
#[serde(
    remote = "TrajectoryKey",
    rename_all = "camelCase",
    deny_unknown_fields
)]
struct RequestedKey {
    source: AgentSessionId,
    ordinal: u64,
    position: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TrajectoryDetailRequest {
    pub page: TrajectoryPageRequest,
    #[serde(deserialize_with = "RequestedKey::deserialize")]
    pub key: TrajectoryKey,
    #[serde(default)]
    pub section: DetailSection,
    #[serde(default)]
    pub offset: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum DetailSection {
    #[default]
    Overview,
    Input,
    Output,
    Changes,
    /// Index in the selected row's authorized attachment references.
    Image(usize),
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrajectoryDetail {
    pub key: TrajectoryKey,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display: Option<crate::AgentToolCallDisplay>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    pub text: String,
    pub next_offset: Option<usize>,
    pub truncated: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrajectoryPage {
    /// Reuse this physical record count when reading a detail from this page.
    pub page_size: usize,
    #[serde(default)]
    pub record_omitted: bool,
    pub through_revision: AgentRevision,
    pub end_ordinal: Option<u64>,
    pub older_cursor: Option<String>,
    pub newer_cursor: Option<String>,
    pub recording: bool,
    pub items_only: bool,
    /// Always in reading order, even when the query reads backwards.
    pub rows: Vec<TrajectoryRow>,
    #[serde(default)]
    pub matches: Vec<TrajectoryKey>,
    pub live: Option<LiveTurn>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveTurn {
    pub turn: AgentTurnId,
    pub step: u32,
    pub phase: AgentTurnPhase,
    pub request: Option<Box<RequestSample>>,
    #[serde(default)]
    pub retrying: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub calls: Vec<LiveCall>,
}

/// Current-step activity without tool arguments, output or approval data.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveCall {
    pub call_id: String,
    pub status: RowStatus,
    pub started_ms: u64,
    pub elapsed_ms: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RowKind {
    Turn,
    TurnEnd,
    User,
    Steering,
    Prompt,
    Skill,
    World,
    Request,
    Reasoning,
    Assistant,
    Tool,
    Result,
    Selection,
    Permission,
    Shell,
    Wake,
    Compaction,
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RowStatus {
    Completed,
    Failed,
    Rejected,
    Cancelled,
    Running,
    Waiting,
    Retrying,
    Incomplete,
    Interrupted,
    #[serde(other)]
    Unknown,
}

/// A duration recovered from history when no dedicated measurement is available.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum HistoricalTiming {
    Activity,
    Command,
    Compaction,
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrajectoryRow {
    pub key: TrajectoryKey,
    pub item_id: Option<AgentHistoryItemId>,
    pub turn: Option<AgentTurnId>,
    pub step: Option<u32>,
    pub call_id: Option<String>,
    pub kind: RowKind,
    pub status: Option<RowStatus>,
    pub label: String,
    pub preview: String,
    #[serde(default)]
    pub timing: AgentTurnTiming,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request: Option<Box<RequestSample>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<ToolSample>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compaction: Option<Box<CompactionInfo>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub difference: Option<RequestDifference>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<crate::AgentImageAttachmentRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal_id: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal_origin: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminal_exit_code: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub child_session: Option<u64>,
    pub started_ms: Option<u64>,
    pub elapsed_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub historical_timing: Option<HistoricalTiming>,
    #[serde(default)]
    pub truncated: bool,
}

impl TrajectoryRow {
    /// Both a service page and a client joining adjacent pages can complete
    /// the call row from its result. Keep unrelated attempts separate.
    pub fn attach_result(&mut self, result: &mut Self) -> bool {
        if self.kind != RowKind::Tool
            || result.kind != RowKind::Result
            || self.call_id.is_none()
            || self.key.source != result.key.source
            || self.turn != result.turn
            || self.call_id != result.call_id
            || self.step.zip(result.step).is_some_and(|(a, b)| a != b)
        {
            return false;
        }
        self.status = result.status;
        self.started_ms = result.started_ms.or(self.started_ms);
        self.elapsed_ms = result.elapsed_ms;
        self.historical_timing = result.historical_timing;
        self.truncated = result.truncated;
        self.tool.clone_from(&result.tool);
        self.terminal_id = result.terminal_id.or(self.terminal_id);
        result.terminal_id = self.terminal_id;
        result.terminal_origin.clone_from(&self.terminal_origin);
        self.terminal_exit_code = result.terminal_exit_code;
        self.child_session = result.child_session;
        result.step = result.step.or(self.step);
        result.provider.clone_from(&self.provider);
        true
    }

    pub fn new(
        key: TrajectoryKey,
        turn: Option<AgentTurnId>,
        kind: RowKind,
        label: impl Into<String>,
    ) -> Self {
        Self {
            key,
            turn,
            kind,
            label: label.into(),
            item_id: None,
            step: None,
            call_id: None,
            status: None,
            preview: String::new(),
            timing: AgentTurnTiming::default(),
            request: None,
            tool: None,
            compaction: None,
            difference: None,
            provider: None,
            images: Vec::new(),
            terminal_id: None,
            terminal_origin: None,
            terminal_exit_code: None,
            child_session: None,
            started_ms: None,
            elapsed_ms: None,
            historical_timing: None,
            truncated: false,
        }
    }
}
