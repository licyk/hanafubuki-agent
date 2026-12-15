use hanafubuki_agent_contracts::AgentBackgroundWork;
use hanafubuki_agent_contracts::AgentSessionId;
use hanafubuki_agent_execution::AgentBackgroundTerminalSnapshot;
use hanafubuki_agent_execution::{AgentExecutionGeneration, AgentExecutionId};
use hanafubuki_agent_model_api::ModelReasoningEffort;
use hanafubuki_agent_session_types::AgentEvent;
use serde::Deserialize;
use serde::Serialize;
use std::collections::BTreeMap;

/// What the Agent tells its host about the sessions' background work.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AgentBackgroundEvent {
    /// A root has wake events and no turn: `submit_wake_turn_with_sink`
    /// starts the turn that reads them. Ignoring it leaves them queued for
    /// the session's next turn.
    Woken { session_id: AgentSessionId },
    /// What `background_tasks(root)` answers changed: an agent of the tree
    /// started, ended, or changed its title or model; an event was queued
    /// on `root` or delivered; its wakes paused or resumed. Read it again:
    /// the event is a hint, the snapshot is the truth.
    Changed { root: AgentSessionId },
    /// An event of the turn a sub-agent of `root`'s tree runs: its start,
    /// an approval or a question it asks or that was answered, and its end
    /// (completed, cancelled or failed). Nothing else of the turn is told:
    /// its journal has the rest.
    Child {
        root: AgentSessionId,
        session_id: AgentSessionId,
        event: Box<AgentEvent>,
    },
}

/// What a session's background work holds open, and what came of it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentBackgroundStatus {
    /// Its sub-agents still working and model-started terminals still running.
    pub work: AgentBackgroundWork,
    /// The events queued on it that no turn has delivered yet.
    pub pending_wake_events: usize,
    pub wake: AgentWakeState,
}

/// Whether a session is woken for its background work.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", tag = "state")]
pub enum AgentWakeState {
    On,
    /// Its events queue and wait for the person's next message.
    Paused {
        reason: AgentWakePause,
    },
    /// `wakeOnBackgroundTasks` is off, or the session is never woken (a
    /// side conversation, a review).
    Off,
}

/// Why a root's wakes are paused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AgentWakePause {
    /// The person interrupted one of its turns.
    PersonInterrupted,
    /// Its tree ran [`MAXIMUM_WOKEN_TURNS`] woken turns since the person's
    /// last message.
    RunawayBound,
}

/// A root's background work in full: what a task manager lists.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentBackgroundTasks {
    /// The tree’s live work, including agents whose last turn failed.
    pub work: AgentBackgroundWork,
    /// The sub-agents of its tree, oldest first.
    pub agents: Vec<AgentSubagentStatus>,
    /// The background terminals of its tree, including their recent output.
    pub terminals: Vec<AgentBackgroundTerminal>,
    /// The events queued on the root that no turn has delivered yet.
    pub pending_wake_events: usize,
    pub wake: AgentWakeState,
}

impl AgentBackgroundTasks {
    /// A root with nothing in the background, as a host knows it before it
    /// is told anything.
    pub fn idle() -> Self {
        Self {
            work: AgentBackgroundWork::default(),
            agents: Vec::new(),
            terminals: Vec::new(),
            pending_wake_events: 0,
            wake: AgentWakeState::On,
        }
    }
}

/// A subagent of a session, as an interface lists it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentSubagentStatus {
    pub session_id: AgentSessionId,
    pub parent_session_id: AgentSessionId,
    /// Levels below the main conversation (one or two).
    pub depth: usize,
    /// Its task name, the title of its session.
    pub title: String,
    pub status: AgentSubagentState,
    /// The Provider (its id), model and reasoning effort its session runs
    /// on now; no effort is the Provider's default.
    pub provider_id: String,
    pub model: String,
    pub reasoning_effort: Option<ModelReasoningEffort>,
    /// The start of its latest answer, if it has answered.
    pub last_answer: Option<String>,
    /// When its current state began (its turn started, or ended), in Unix
    /// milliseconds; `None` for an agent this Agent instance has not run.
    /// An interface shows how long it has been running from it.
    pub state_since: Option<u64>,
}

/// Whether a subagent runs a turn.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AgentSubagentState {
    Running,
    /// Its turn ended while its background work or updates remain.
    Waiting,
    /// The person closed the agent.
    Closed,
    /// Its latest turn ended (or was interrupted); it takes follow-up tasks.
    Idle,
    /// Its latest turn failed.
    Failed,
}

/// A background terminal of a session in a tree.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentBackgroundTerminal {
    /// The session whose `exec_command` started it.
    pub owner: AgentSessionId,
    pub owner_title: Option<String>,
    pub terminal: AgentBackgroundTerminalSnapshot,
}

/// A specific execution within its owning session, independent of list order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AgentTerminalTarget {
    pub owner: AgentSessionId,
    pub execution_id: AgentExecutionId,
    pub generation: AgentExecutionGeneration,
}

impl AgentBackgroundTerminal {
    pub fn target(&self) -> AgentTerminalTarget {
        AgentTerminalTarget {
            owner: self.owner,
            execution_id: self.terminal.execution_id,
            generation: self.terminal.generation,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum AgentTaskAction {
    CloseAgent {
        session_id: AgentSessionId,
    },
    CloseTerminal(AgentTerminalTarget),
    /// Only the confirmed targets in the selected root's task view, grouped by owner.
    CloseRootTerminals {
        targets: Vec<AgentTerminalTarget>,
    },
    Resume,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentTaskView {
    pub tasks: AgentBackgroundTasks,
    pub details: BTreeMap<AgentSessionId, AgentTaskDetails>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentTaskDetails {
    pub task: String,
    pub role: String,
    pub work: AgentBackgroundWork,
}
