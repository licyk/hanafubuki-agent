//! The sessions this connection drives, and the turn each has running.
//!
//! A connection's sessions are its own: every event the server forwards is
//! filtered through here, so a client sees only what it created, and two
//! connections to one process never see each other's work.

use std::collections::BTreeMap;

use hanafubuki_agent::{AgentSessionId, AgentTurnAccepted};
use parking_lot::Mutex;

/// The turn a session is running, as its prompt receipt reported it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunningTurn {
    pub turn_id: String,
    pub generation: u64,
}

/// What this connection has registered.
#[derive(Default)]
pub struct Sessions {
    inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    /// Each session this connection created, with its running turn if any.
    sessions: BTreeMap<u64, Option<RunningTurn>>,
}

impl Sessions {
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers a session the client created.
    pub fn insert(&self, session_id: AgentSessionId) {
        self.inner.lock().sessions.insert(session_id.value(), None);
    }

    /// Whether this connection drives `session_id`; a call naming another
    /// connection's session is refused, not served.
    pub fn contains(&self, session_id: u64) -> bool {
        self.inner.lock().sessions.contains_key(&session_id)
    }

    /// Records the turn `accepted` started.
    pub fn started(&self, accepted: &AgentTurnAccepted) {
        if let Some(turn) = self
            .inner
            .lock()
            .sessions
            .get_mut(&accepted.session_id.value())
        {
            *turn = Some(RunningTurn {
                turn_id: accepted.turn_id.to_string(),
                generation: accepted.generation.value(),
            });
        }
    }

    /// Records that the session has nothing running.
    pub fn idle(&self, session_id: u64) {
        if let Some(turn) = self.inner.lock().sessions.get_mut(&session_id) {
            *turn = None;
        }
    }

    /// The turn `session_id` is running, if it is.
    pub fn running(&self, session_id: u64) -> Option<RunningTurn> {
        self.inner
            .lock()
            .sessions
            .get(&session_id)
            .cloned()
            .flatten()
    }

    /// The sessions this connection drives, in the order they were created.
    pub fn ids(&self) -> Vec<u64> {
        self.inner.lock().sessions.keys().copied().collect()
    }
}
