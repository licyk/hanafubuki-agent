// Modified from OpenAI Codex 57a808a392 (Apache-2.0).
use crate::AdvisorSessionStatus;
use crate::AgentBackgroundStatus;
use hanafubuki_agent_contracts::AgentRevision;
use hanafubuki_agent_contracts::AgentSessionId;
use hanafubuki_agent_session_types::AgentImageAttachmentRef;
use hanafubuki_agent_session_types::AgentSessionPage;
use hanafubuki_agent_session_types::AgentSessionRuntimeSnapshot;
use serde::Deserialize;
use serde::Serialize;
use std::collections::HashMap;
use std::path::PathBuf;

/// What [`AgentApplicationService::edit_from_turn`] made: the fork that
/// continues the conversation, and the message it was cut before, to edit
/// and send again.
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AgentEditFromTurn {
    pub session: AgentSessionRuntimeSnapshot,
    pub restored_prompt: String,
    pub restored_images: Vec<AgentImageAttachmentRef>,
}

/// The budgets of a goal; each `None` is unbounded.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentGoalBudgets {
    pub token_budget: Option<u64>,
    pub time_budget_seconds: Option<u64>,
}

/// A session the Agent holds, as the watch sees it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentLiveSession {
    pub session_id: AgentSessionId,
    pub parent: Option<AgentSessionId>,
    pub revision: AgentRevision,
    pub waiting: Option<AgentWaiting>,
    /// What its turn does now: an activity's action and subject.
    pub activity: Option<String>,
    pub pending_wake_events: usize,
}

/// What a session waits on you for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AgentWaiting {
    /// An approval, with what it is for.
    Approval(String),
    /// The answer to a question.
    Question(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AgentProjectGroup {
    pub directory: (Vec<u8>, String),
    pub project: (Vec<u8>, String),
}

#[derive(Debug, Serialize, Deserialize)]
pub struct AgentProjectPage {
    pub page: AgentSessionPage,
    pub places: HashMap<String, AgentProjectGroup>,
}

/// A catch-up on a session.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentRecap {
    /// The goal, the progress made and what blocks it, in plain text.
    pub summary: String,
    /// An unanswered question for the user, an agreed next step or the
    /// remedy for the current blocker, if there is one.
    pub next_action: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentSessionStatusView {
    pub session: AgentSessionRuntimeSnapshot,
    pub advisor: Option<AdvisorSessionStatus>,
    pub background: Option<AgentBackgroundStatus>,
    pub tree_background: Option<AgentBackgroundStatus>,
    pub git_branch: Option<String>,
    pub images_refused: Option<String>,
}

/// A worktree under the data directory's `worktrees/`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentWorktree {
    /// Its root.
    pub path: PathBuf,
    /// The commit checked out.
    pub head: String,
    /// The branch checked out; `None` while detached, as a new worktree is.
    pub branch: Option<String>,
    /// The session it belongs to.
    pub owner: Option<AgentSessionId>,
}

pub const MAXIMUM_IMAGE_PIXELS: u64 = 40_000_000;

pub const MAXIMUM_SOURCE_IMAGES_BYTES: usize = 64 * 1024 * 1024;

pub const MAXIMUM_SOURCE_IMAGE_BYTES: usize = 20 * 1024 * 1024;
