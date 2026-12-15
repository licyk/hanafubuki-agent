//! Durable, storage-neutral Agent history contracts.
//!
//! Canonical records contain incremental history mutations and optionally a
//! runtime checkpoint at a recovery boundary. Concrete stores must persist the
//! JSONL record before updating any rebuildable query projection.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::{
    AgentActivitySnapshot, AgentCompactionSnapshot, AgentContextWindowSnapshot, AgentEventSequence,
    AgentGeneration, AgentMemoryContributionState, AgentMessageId, AgentModelUsage,
    AgentNoProgressState, AgentRevision, AgentSessionConfig, AgentSessionId, AgentSessionLifecycle,
    AgentSessionRuntimeSnapshot, AgentSessionSummary, AgentSessionTitle, AgentSteeringInput,
    AgentSteeringSequence, AgentTaskPlanSnapshot, AgentTurnBudgetLedger, AgentTurnBudgetPolicy,
    AgentTurnId, AgentTurnPhase, AgentTurnTerminalReason, AgentUserInputRequest, ConversationItem,
};

pub const AGENT_HISTORY_FORMAT_VERSION: u32 = 5;
pub const AGENT_SESSION_PAGE_SIZE_MAX: usize = 100;
pub const AGENT_TRANSCRIPT_PAGE_SIZE_MAX: usize = 200;
/// The most messages `AgentHistoryStore::recent_user_messages` returns.
pub const RECENT_USER_MESSAGES_MAX: usize = 1_000;

/// A recent input projected from its committed item. Only a recorded
/// user command can restore shell mode.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum AgentRecentInput {
    Message { text: String },
    Shell { command: String },
}

impl AgentRecentInput {
    pub fn into_text(self) -> String {
        match self {
            Self::Message { text } => text,
            Self::Shell { command } => format!("!{command}"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum AgentTurnRecovery {
    InterruptedAtStartup {
        synthetic_tool_outputs: usize,
        recovered_steering_inputs: usize,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersistedAgentTurn {
    pub id: AgentTurnId,
    pub generation: AgentGeneration,
    pub phase: AgentTurnPhase,
    pub sampling_step: u32,
    pub reasoning: crate::AgentReasoningCheckpoint,
    pub final_answer_message_id: Option<AgentMessageId>,
    pub last_error: Option<String>,
    pub terminal_reason: Option<AgentTurnTerminalReason>,
    pub created_at: u128,
    pub updated_at: u128,
    pub recovery: Option<AgentTurnRecovery>,
    pub budget_ledger: AgentTurnBudgetLedger,
    pub no_progress: AgentNoProgressState,
    pub pending_steering: Vec<AgentSteeringInput>,
    /// Completed user commands awaiting the response to an in-flight request.
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "read_shell_results"
    )]
    pub pending_shell_results: Vec<ConversationItem>,
    pub next_steering_sequence: u64,
    pub last_consumed_steering_sequence: Option<AgentSteeringSequence>,
    pub model_session_generation: crate::AgentModelSessionGeneration,
    pub permission_mode: hanafubuki_agent_approval::AgentPermissionMode,
}

fn read_shell_results<'de, D: serde::Deserializer<'de>>(
    source: D,
) -> Result<Vec<ConversationItem>, D::Error> {
    let serde_json::Value::Array(items) = serde_json::Value::deserialize(source)? else {
        return Ok(Vec::new());
    };
    Ok(items
        .into_iter()
        .filter_map(|value| serde_json::from_value(value).ok())
        .filter(|item| matches!(item, ConversationItem::UserShellCommand { .. }))
        .collect())
}

impl PersistedAgentTurn {
    pub fn completion_timing(&self) -> AgentTurnTiming {
        AgentTurnTiming::completed(
            self.created_at,
            self.updated_at,
            self.reasoning.snapshot().turn_completed_millis,
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct AgentHistoryItemId(u64);

impl AgentHistoryItemId {
    pub const fn new(value: u64) -> Self {
        Self(value)
    }

    pub const fn value(self) -> u64 {
        self.0
    }
}

impl fmt::Display for AgentHistoryItemId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(formatter)
    }
}

/// Server measurements for the completed turn, retained on its last display item.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentTurnTiming {
    pub turn_working_millis: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_completed_at_millis: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_thought_millis: Option<u64>,
}

impl AgentTurnTiming {
    pub fn completed(started: u128, ended: u128, thinking: u128) -> Self {
        Self {
            turn_working_millis: ended.checked_sub(started).and_then(|ms| ms.try_into().ok()),
            turn_completed_at_millis: ended.try_into().ok(),
            turn_thought_millis: u64::try_from(thinking).ok().filter(|ms| *ms > 0),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentHistoryItem {
    pub source_session_id: AgentSessionId,
    pub item_id: AgentHistoryItemId,
    pub item_revision: u64,
    pub turn_id: Option<AgentTurnId>,
    pub logical_segment: u32,
    pub logical_order: u64,
    /// Milliseconds spent processing this item's turn. Present only on the
    /// final durable display item after that turn reaches a terminal phase.
    #[serde(flatten)]
    pub timing: AgentTurnTiming,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_final_answer_message_id: Option<AgentMessageId>,
    pub content: ConversationItem,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum AgentHistoryMutation {
    AppendItem { item: AgentHistoryItem },
    UpsertItemSnapshot { item: AgentHistoryItem },
    SetModelContextBoundary { boundary: AgentModelContextBoundary },
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
#[allow(
    clippy::large_enum_variant,
    reason = "public persisted state, one per session; a box would change the type its users build"
)]
pub enum AgentModelContextBoundary {
    #[default]
    Full,
    Compacted {
        checkpoint: AgentCompactionCheckpoint,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentCompactionCheckpoint {
    pub checkpoint_item_id: AgentHistoryItemId,
    pub snapshot: AgentCompactionSnapshot,
    pub replacement_history: Vec<AgentHistoryItem>,
    pub window_chain: Vec<AgentContextWindowSnapshot>,
    pub future_items_after_item_id: u64,
    /// SHA-256 of the frozen canonical initial context used for this window.
    pub initial_context_digest: [u8; 32],
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersistedAgentRuntimeState {
    pub id: AgentSessionId,
    pub forked_from_session_id: Option<AgentSessionId>,
    /// The session this one is a child of. Like `origin`, `cwd` and
    /// `branch`, absent from a record written before it existed, and left
    /// out when none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_session_id: Option<AgentSessionId>,
    #[serde(
        default,
        deserialize_with = "crate::model::tolerant_origin",
        skip_serializing_if = "Option::is_none"
    )]
    pub origin: Option<crate::AgentSessionOrigin>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub execution_root: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub additional_roots: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(default)]
    pub title: Option<AgentSessionTitle>,
    /// The session's goal; absent from a record written before goals
    /// existed, left out when none, and read as none when unreadable.
    #[serde(
        default,
        deserialize_with = "crate::model::tolerant_goal",
        skip_serializing_if = "Option::is_none"
    )]
    pub goal: Option<crate::AgentGoal>,
    pub generation: AgentGeneration,
    pub revision: AgentRevision,
    pub config: AgentSessionConfig,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permission_mode: Option<hanafubuki_agent_approval::AgentPermissionMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox_mode: Option<hanafubuki_agent_foundation::agent_settings::AgentSandboxMode>,
    #[serde(default)]
    pub memory_contribution: AgentMemoryContributionState,
    pub turn_budget_policy: AgentTurnBudgetPolicy,
    pub lifecycle: AgentSessionLifecycle,
    pub usage: Option<AgentModelUsage>,
    pub context_window: AgentContextWindowSnapshot,
    pub compaction: Option<AgentCompactionSnapshot>,
    /// The hierarchical compression state (`hierarchical` strategy, or the
    /// blocks it left when the session switched away), as a store loads it:
    /// the chain of `compression_update`s folded. The kernel writes it in no
    /// record; a record written before the chain existed carries the whole
    /// state here, which a store reads as a snapshot. A state that cannot be
    /// read is dropped with a warning.
    #[serde(
        default,
        deserialize_with = "crate::model::tolerant_compression_state",
        skip_serializing_if = "Option::is_none"
    )]
    pub compression: Option<crate::AgentCompressionState>,
    /// The link of the compression chain this checkpoint adds, when it
    /// changed the state: a snapshot, a delta since the previous link, or the
    /// state's end. One that cannot be read is `Unreadable`.
    #[serde(
        default,
        deserialize_with = "crate::model::tolerant_compression_update",
        skip_serializing_if = "Option::is_none"
    )]
    pub compression_update: Option<crate::AgentCompressionUpdate>,
    pub turn: Option<PersistedAgentTurn>,
    /// The wake events not yet delivered; left out by a session that never
    /// queued one, and read one event at a time.
    #[serde(default, skip_serializing_if = "crate::AgentWakeQueue::is_unused")]
    pub wake_queue: crate::AgentWakeQueue,
    pub activities: Vec<AgentActivitySnapshot>,
    pub task_plan: Option<AgentTaskPlanSnapshot>,
    pub pending_user_input: Option<AgentUserInputRequest>,
    pub next_message_id: u64,
    pub next_history_item_id: u64,
    pub model_context_boundary: AgentModelContextBoundary,
    pub history_base: Option<AgentHistoryBase>,
    pub created_at: u128,
    pub updated_at: u128,
}

impl PersistedAgentRuntimeState {
    pub fn summary(&self) -> AgentSessionSummary {
        AgentSessionSummary {
            session_id: self.id,
            forked_from_session_id: self.forked_from_session_id,
            parent_session_id: self.parent_session_id,
            origin: self.origin,
            cwd: self.cwd.clone(),
            branch: self.branch.clone(),
            generation: self.generation,
            revision: self.revision,
            provider_id: self.config.provider_id.clone(),
            provider_protocol: self.config.provider_protocol,
            model: self.config.model.clone(),
            mode: self.config.mode,
            role: self.config.scope.role.clone(),
            reasoning_effort: self.config.reasoning_effort.clone(),
            title: self.title.clone(),
            lifecycle: self.lifecycle,
            usage: self.usage,
            compaction: self.compaction.clone(),
            latest_turn_phase: self.turn.as_ref().map(|turn| turn.phase),
            created_at: self.created_at,
            updated_at: self.updated_at,
            recovery_marker: self.turn.as_ref().and_then(|turn| turn.recovery),
        }
    }

    /// The same unfinished work requires settlement at startup or when a
    /// previous writer releases this session after startup.
    pub fn needs_recovery(&self) -> bool {
        self.turn
            .as_ref()
            .is_some_and(|turn| !turn.phase.is_terminal() || turn.reasoning.is_active())
            || self
                .compaction
                .as_ref()
                .is_some_and(|compaction| !compaction.status.is_terminal())
            || self.pending_user_input.is_some()
            || self
                .activities
                .iter()
                .any(|activity| !activity.phase.is_terminal())
    }

    /// The first replacement item is allocated by the session installing the
    /// window. A later unsuccessful compaction leaves that window in place.
    pub fn inherited_checkpoint_base(&self) -> Option<AgentHistoryBase> {
        let base = self.history_base?;
        let AgentModelContextBoundary::Compacted { checkpoint } = &self.model_context_boundary
        else {
            return None;
        };
        (self.compaction.is_none()
            || checkpoint
                .replacement_history
                .first()
                .is_some_and(|item| item.source_session_id != self.id))
        .then_some(base)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentHistoryBase {
    pub session_id: AgentSessionId,
    pub end_ordinal_exclusive: u64,
    pub end_byte_offset: u64,
}

/// The persisted record where a fork leaves its source.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentHistoryForkPoint {
    BeforeTurn(AgentTurnId),
    ThroughItem(AgentHistoryItemId),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentConversationCommit {
    #[serde(
        default,
        deserialize_with = "crate::trajectory::decode_measurements",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub measurements: Vec<crate::trajectory::Measurement>,
    pub runtime: PersistedAgentRuntimeState,
    pub history_mutations: Vec<AgentHistoryMutation>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentConversationDelta {
    pub measurements: Vec<crate::trajectory::Measurement>,
    pub session_id: AgentSessionId,
    pub session_revision: AgentRevision,
    pub session_updated_at: u128,
    pub history_mutations: Vec<AgentHistoryMutation>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentHistoryRecordPayload {
    #[serde(
        default,
        deserialize_with = "crate::trajectory::decode_measurements",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub measurements: Vec<crate::trajectory::Measurement>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub runtime_checkpoint: Option<PersistedAgentRuntimeState>,
    pub history_mutations: Vec<AgentHistoryMutation>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentHistoryRecord {
    pub format_version: u32,
    pub session_id: AgentSessionId,
    pub ordinal: u64,
    pub recorded_at: u128,
    pub commit_id: String,
    pub session_revision: AgentRevision,
    pub session_updated_at: u128,
    pub payload: AgentHistoryRecordPayload,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentHistorySortDirection {
    Ascending,
    #[default]
    Descending,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AgentSessionListRequest {
    /// Exclude sessions with no turn before applying the cursor and page size.
    #[serde(default)]
    pub with_turns: bool,
    pub page_size: usize,
    pub cursor: Option<String>,
    pub lifecycle: AgentSessionLifecycle,
    pub direction: AgentHistorySortDirection,
    pub search: Option<String>,
    #[serde(default)]
    pub parent: AgentSessionParentFilter,
    /// Only the sessions whose workspace's primary root is this one, as
    /// each recorded it; none: the sessions of every workspace.
    #[serde(default)]
    pub cwd: Option<String>,
}

/// Which sessions a list holds by their parent.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AgentSessionParentFilter {
    /// The sessions without a parent: the list a person picks from.
    #[default]
    TopLevel,
    /// The children of one session.
    ChildrenOf(AgentSessionId),
}

impl Default for AgentSessionListRequest {
    fn default() -> Self {
        Self {
            with_turns: false,
            page_size: 50,
            cursor: None,
            lifecycle: AgentSessionLifecycle::Available,
            direction: AgentHistorySortDirection::Descending,
            search: None,
            parent: AgentSessionParentFilter::TopLevel,
            cwd: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentSessionPage {
    pub sessions: Vec<AgentSessionSummary>,
    pub next_cursor: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AgentTranscriptPageRequest {
    pub session_id: AgentSessionId,
    pub page_size: usize,
    pub cursor: Option<String>,
    pub direction: AgentHistorySortDirection,
    pub through_revision: Option<AgentRevision>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AgentTurnPageRequest {
    pub session_id: AgentSessionId,
    pub turn_id: AgentTurnId,
    pub page_size: usize,
    pub cursor: Option<String>,
    pub direction: AgentHistorySortDirection,
    pub through_revision: Option<AgentRevision>,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentTranscriptPage {
    pub items: Vec<AgentHistoryItem>,
    pub older_cursor: Option<String>,
    pub newer_cursor: Option<String>,
    pub through_revision: AgentRevision,
}

impl Serialize for AgentTranscriptPage {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct PresentationPage<'a> {
            items: Vec<AgentHistoryItem>,
            older_cursor: &'a Option<String>,
            newer_cursor: &'a Option<String>,
            through_revision: AgentRevision,
        }

        let items = self
            .items
            .iter()
            .filter(|item| !matches!(&item.content, ConversationItem::Reasoning { replay: Some(replay), .. } if replay.is_part_layout()))
            .cloned()
            .map(|mut item| {
                match &mut item.content {
                    ConversationItem::AssistantMessage { model_text, .. } => *model_text = None,
                    ConversationItem::Reasoning { replay, .. } => *replay = None,
                    _ => {}
                }
                item
            })
            .collect();
        PresentationPage {
            items,
            older_cursor: &self.older_cursor,
            newer_cursor: &self.newer_cursor,
            through_revision: self.through_revision,
        }
        .serialize(serializer)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentSessionOpenResult {
    pub runtime: AgentSessionRuntimeSnapshot,
    pub transcript: AgentTranscriptPage,
    pub through_revision: AgentRevision,
    pub next_event_sequence: AgentEventSequence,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentRecoveredSession {
    pub runtime: PersistedAgentRuntimeState,
    pub model_context: Vec<AgentHistoryItem>,
}

/// A recovery candidate the store could not load. Its files stay as they
/// are; recovery quarantines it and loads the others.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentRecoveryLoadFailure {
    pub session_id: AgentSessionId,
    pub error: AgentHistoryStoreError,
}

/// A session startup could not recover. Its files are kept and a later
/// activation must pass the same checks before the session becomes live.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentQuarantinedSession {
    pub session_id: AgentSessionId,
    pub reason: String,
}

/// What start-up recovery did: the sessions it restored and the ones it
/// quarantined.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AgentRecoveryReport {
    pub restored: usize,
    pub quarantined: Vec<AgentQuarantinedSession>,
    /// Turns settled in this recovery pass, not earlier interruptions.
    pub interrupted_turns: Vec<AgentSessionId>,
    /// Executions whose running activities this pass settled.
    pub interrupted_executions: Vec<AgentInterruptedExecution>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentInterruptedExecution {
    pub session_id: AgentSessionId,
    pub execution_id: u64,
    pub command: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AgentHistoryStoreError {
    NotFound {
        session_id: AgentSessionId,
    },
    StaleRevision,
    InvalidRequest(String),
    InvalidCursor(String),
    IncompatibleFormat {
        found: u32,
        expected: u32,
    },
    CorruptHistory(String),
    ReferencedByFork {
        session_id: AgentSessionId,
    },
    /// A session file the history keeps but the index does not hold (a
    /// rollout moved to `.recovery`, one refused at open) forks from the
    /// session or names one of its attachments, so deleting it would take
    /// what that file needs. `dependents` names each file, with its session
    /// when the name says it.
    ReferencedByQuarantinedSession {
        session_id: AgentSessionId,
        dependents: Vec<String>,
    },
    ProjectionUnavailable(String),
    ShuttingDown,
    /// Shutdown's deadline passed before the session's writer stopped.
    WriterDidNotStop {
        session_id: AgentSessionId,
    },
    Io(String),
}

impl fmt::Display for AgentHistoryStoreError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound { session_id } => {
                write!(formatter, "Agent session {session_id} not found")
            }
            Self::StaleRevision => formatter.write_str("stale Agent history revision"),
            Self::InvalidRequest(message) => {
                write!(formatter, "invalid Agent history request: {message}")
            }
            Self::InvalidCursor(message) => {
                write!(formatter, "invalid Agent history cursor: {message}")
            }
            Self::IncompatibleFormat { found, expected } => write!(
                formatter,
                "incompatible Agent history format {found}; expected {expected}"
            ),
            Self::CorruptHistory(message) => write!(formatter, "corrupt Agent history: {message}"),
            Self::ReferencedByFork { session_id } => {
                write!(
                    formatter,
                    "Agent session {session_id} is referenced by a fork"
                )
            }
            Self::ReferencedByQuarantinedSession {
                session_id,
                dependents,
            } => write!(
                formatter,
                "Agent session {session_id} cannot be deleted: quarantined session files that \
                 the history keeps still need its history or attachments ({}); restore or \
                 remove them first",
                dependents.join("; ")
            ),
            Self::ProjectionUnavailable(message) => {
                write!(formatter, "Agent history projection unavailable: {message}")
            }
            Self::ShuttingDown => formatter.write_str("Agent history store is shutting down"),
            Self::WriterDidNotStop { session_id } => write!(
                formatter,
                "the Agent history writer of session {session_id} did not stop before the \
                 shutdown deadline; appends it had not acknowledged are not durable"
            ),
            Self::Io(message) => write!(formatter, "Agent history I/O failed: {message}"),
        }
    }
}

impl std::error::Error for AgentHistoryStoreError {}
