use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentSessionMode {
    Default,
    /// Explore and propose a plan before implementing it.
    Plan,
}

/// An embedding client sets this turn extension when it cannot present asynchronous questions.
#[derive(Clone, Copy, Debug, Default)]
pub struct DisableAsyncUserInput;

/// Why a session was made as another session's child.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentSessionOrigin {
    /// A side conversation: a question asked beside the parent's work.
    Side,
    /// A subagent the parent's model started.
    Subagent,
    /// A review of the parent's work.
    Review,
}

/// Who asked for a turn. The kernel only carries it to the observers
/// (`AgentNotification::TurnAdmitted`); it changes nothing in the turn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AgentTurnOrigin {
    /// A message the user wrote and submitted from the interface.
    User,
    /// Anything else: a turn started through the service API, or the fixed
    /// instruction a plan implementation sends.
    #[default]
    Programmatic,
}

/// What a session's background work holds open, which the session is woken
/// for when it ends: its sub-agents still working (running a turn, or
/// waiting on work of their own) and its background terminals.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentBackgroundWork {
    pub agents: usize,
    pub terminals: usize,
}

impl AgentBackgroundWork {
    pub fn is_empty(&self) -> bool {
        self.agents == 0 && self.terminals == 0
    }
}

/// A turn extension, frozen at the turn's admission: whether the session is
/// woken for its background work (its wake policy is on), so what the
/// model is told about waiting can say so.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TurnWake {
    pub on: bool,
}

/// The configured Plan effort captured at turn admission.
#[derive(Clone, Debug)]
pub struct PlanReasoningEffort(
    pub hanafubuki_agent_foundation::agent_settings::ModelReasoningEffort,
);

/// How long a `!` command's process may run (not including shutdown grace).
/// Set by the host from its command-timeout option at turn admission; when
/// absent, a `!` command's tool call uses the turn's tool idle timeout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UserCommandTimeout(pub std::time::Duration);
