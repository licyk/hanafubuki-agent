use hanafubuki_agent_contracts::AgentSessionId;
use serde::Deserialize;
use serde::Serialize;
use std::collections::BTreeMap;
use std::collections::BTreeSet;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentInterfacePatch {
    pub pinned: Vec<(AgentSessionId, bool)>,
    pub hidden: Vec<(AgentSessionId, bool)>,
    pub seen: Vec<(AgentSessionId, Option<u128>)>,
    pub mention: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentInterfaceState {
    pub agents: AgentsMarks,
    pub mention_usage: Vec<String>,
    #[serde(default)]
    pub command_usage: Vec<String>,
    pub warning: Option<String>,
    #[serde(default)]
    pub revision: u64,
}

/// Keep independent frequency windows for confirmed mentions and commands,
/// matching the terminal's existing recent mention history.
pub fn record_selection(history: &mut Vec<String>, identity: String) {
    history.push(identity);
    history.drain(..history.len().saturating_sub(50));
}

/// What the command center keeps of the sessions.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentsMarks {
    pub pinned: BTreeSet<AgentSessionId>,
    pub hidden: BTreeSet<AgentSessionId>,
    /// When each session was last shown (milliseconds since the epoch).
    pub seen: BTreeMap<AgentSessionId, u128>,
}

impl AgentsMarks {
    /// Whether `session_id` changed (`updated_at`) after it was last shown;
    /// one never shown here is not.
    pub fn unread(&self, session_id: AgentSessionId, updated_at: u128) -> bool {
        self.seen
            .get(&session_id)
            .is_some_and(|seen| updated_at > *seen)
    }

    /// Forgets a deleted session.
    pub fn forget(&mut self, session_id: AgentSessionId) {
        self.pinned.remove(&session_id);
        self.hidden.remove(&session_id);
        self.seen.remove(&session_id);
    }
}
