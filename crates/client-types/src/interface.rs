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
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentInterfaceState {
    pub agents: AgentsMarks,
    pub mention_usage: Vec<String>,
    pub warning: Option<String>,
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
