use crate::{
    AgentCompactionId, AgentCompactionImplementation, AgentCompactionPhase, AgentCompactionReason,
    AgentCompactionStatus, AgentCompactionUsage, AgentContextWindowId, AgentRevision,
    AgentSessionConfig, AgentTurnId, PersistedAgentRuntimeState,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum DecisionSource {
    Manual,
    NewContext,
    Estimated,
    Calibrated,
    CountApi,
    ProviderRejection,
    HierarchicalEscape,
    LastContext,
    #[serde(other)]
    Unknown,
}

/// The actual admission inputs. Missing counts are distinct from zero.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompactionDecision {
    pub source: DecisionSource,
    #[serde(default, deserialize_with = "super::measurement::optional")]
    pub estimated: Option<u64>,
    #[serde(default, deserialize_with = "super::measurement::optional")]
    pub active: Option<u64>,
    #[serde(default, deserialize_with = "super::measurement::optional")]
    pub threshold: Option<u64>,
    #[serde(default, deserialize_with = "super::measurement::optional")]
    pub background_threshold: Option<u64>,
    #[serde(default, deserialize_with = "super::measurement::optional")]
    pub output_reserve: Option<u64>,
}

impl CompactionDecision {
    pub fn from_source(source: DecisionSource) -> Self {
        Self {
            source,
            estimated: None,
            active: None,
            threshold: None,
            background_threshold: None,
            output_reserve: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum CompactionStage {
    Reserved,
    Running,
    Generated,
    Installed,
    Failed,
    Cancelled,
    Discarded,
    Folded,
    Fallback,
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompressionFold {
    pub call_id: String,
    pub blocks: usize,
    pub tokens: u64,
    pub tier: u8,
}

/// A transition, never a fresh diagnosis from today's settings. Standard
/// compactions already have durable status snapshots. Only background work
/// before adoption and hierarchical folds need their own event.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompactionInfo {
    pub stage: CompactionStage,
    pub provider: String,
    pub model: String,
    pub window: AgentContextWindowId,
    pub at_ms: u64,
    #[serde(
        default,
        deserialize_with = "super::measurement::optional",
        skip_serializing_if = "Option::is_none"
    )]
    pub turn: Option<AgentTurnId>,
    #[serde(
        default,
        deserialize_with = "super::measurement::optional",
        skip_serializing_if = "Option::is_none"
    )]
    pub id: Option<AgentCompactionId>,
    #[serde(
        default,
        deserialize_with = "super::measurement::optional",
        skip_serializing_if = "Option::is_none"
    )]
    pub source_revision: Option<AgentRevision>,
    #[serde(
        default,
        deserialize_with = "super::measurement::optional",
        skip_serializing_if = "Option::is_none"
    )]
    pub phase: Option<AgentCompactionPhase>,
    #[serde(
        default,
        deserialize_with = "super::measurement::optional",
        skip_serializing_if = "Option::is_none"
    )]
    pub implementation: Option<AgentCompactionImplementation>,
    #[serde(
        default,
        deserialize_with = "super::measurement::optional",
        skip_serializing_if = "Option::is_none"
    )]
    pub reason: Option<AgentCompactionReason>,
    #[serde(
        default,
        deserialize_with = "super::measurement::optional",
        skip_serializing_if = "Option::is_none"
    )]
    pub decision: Option<CompactionDecision>,
    #[serde(
        default,
        deserialize_with = "super::measurement::optional",
        skip_serializing_if = "Option::is_none"
    )]
    pub capacity: Option<u64>,
    #[serde(
        default,
        deserialize_with = "super::measurement::optional",
        skip_serializing_if = "Option::is_none"
    )]
    pub target: Option<AgentContextWindowId>,
    #[serde(
        default,
        deserialize_with = "super::measurement::optional",
        skip_serializing_if = "Option::is_none"
    )]
    pub next_estimate: Option<u64>,
    #[serde(
        default,
        deserialize_with = "super::measurement::optional",
        skip_serializing_if = "Option::is_none"
    )]
    pub usage: Option<AgentCompactionUsage>,
    #[serde(
        default,
        deserialize_with = "super::measurement::optional",
        skip_serializing_if = "Option::is_none"
    )]
    pub elapsed_ms: Option<u64>,
    #[serde(
        default,
        deserialize_with = "super::measurement::optional",
        skip_serializing_if = "Option::is_none"
    )]
    pub fold: Option<CompressionFold>,
}

impl CompactionInfo {
    pub fn new(
        stage: CompactionStage,
        config: &AgentSessionConfig,
        window: AgentContextWindowId,
        at_ms: u64,
    ) -> Self {
        Self {
            stage,
            provider: config.provider_id.clone(),
            model: config.model.clone(),
            capacity: config.context_window_tokens,
            window,
            at_ms,
            turn: None,
            id: None,
            source_revision: None,
            phase: None,
            implementation: None,
            reason: None,
            decision: None,
            target: None,
            next_estimate: None,
            usage: None,
            elapsed_ms: None,
            fold: None,
        }
    }

    pub(super) fn transition(
        state: &PersistedAgentRuntimeState,
        previous: Option<(AgentCompactionId, AgentCompactionStatus)>,
    ) -> Option<Self> {
        let c = state.compaction.as_ref()?;
        let stage = match c.status {
            AgentCompactionStatus::Reserved => CompactionStage::Reserved,
            AgentCompactionStatus::Running => CompactionStage::Running,
            AgentCompactionStatus::ReadyToInstall => CompactionStage::Generated,
            AgentCompactionStatus::Completed => CompactionStage::Installed,
            AgentCompactionStatus::Failed => CompactionStage::Failed,
            AgentCompactionStatus::Cancelled => CompactionStage::Cancelled,
        };
        let mut info = Self::new(stage, &state.config, c.source_window_id, c.updated_at);
        info.id = Some(c.id);
        info.reason = Some(c.reason);
        info.phase = Some(c.phase);
        info.implementation = Some(c.implementation);
        info.source_revision = Some(c.source_revision);
        // Generation can be followed by a failed or cancelled installation.
        // Attribute the interval only once, at the end of generation.
        if matches!(
            stage,
            CompactionStage::Generated | CompactionStage::Failed | CompactionStage::Cancelled
        ) && previous != Some((c.id, AgentCompactionStatus::ReadyToInstall))
        {
            info.elapsed_ms = c.updated_at.checked_sub(c.created_at);
        }
        if c.phase != AgentCompactionPhase::StandaloneTurn {
            info.turn = state
                .turn
                .as_ref()
                .filter(|t| c.turn_generation == Some(t.generation))
                .map(|t| t.id);
        }
        if stage == CompactionStage::Generated {
            info.usage = c.usage;
        }
        if stage == CompactionStage::Installed
            && c.target_window.window_id == state.context_window.window_id
        {
            info.target = Some(state.context_window.window_id);
            info.next_estimate = state.usage.and_then(|u| u.context_consumed_tokens);
        }
        Some(info)
    }
}
