//! The sessions this client drives, with the last sequence it handed on for
//! each. A reconnect works from here: the peer kept running them while this
//! side was away, so taking each back over is how their turns resume.
//!
//! Two writers move a session's watermark: the read loop, as each live event
//! goes by, and a resume answer, which carries what a drop missed. Either
//! way it is where the next reconnect resumes from, so no event is handed on
//! twice.

use parking_lot::Mutex;

/// The sessions driven, and where each has been followed to.
#[derive(Default)]
pub(crate) struct Driven {
    sessions: std::collections::BTreeMap<u64, u64>,
}

impl Driven {
    /// Notes that this client drives `session_id`, and the sequence it has
    /// handed on so far.
    pub(crate) fn drive(&mut self, session_id: u64) {
        self.sessions.entry(session_id).or_insert(0);
    }

    /// The sessions to resume, and where each resumes from.
    pub(crate) fn entries(&self) -> Vec<(u64, u64)> {
        self.sessions.iter().map(|(id, at)| (*id, *at)).collect()
    }

    /// Whether this client drives `session_id`.
    pub(crate) fn drives(&self, session_id: u64) -> bool {
        self.sessions.contains_key(&session_id)
    }

    /// Moves the session on to `sequence`, which it has now been handed on
    /// through.
    pub(crate) fn advance(&mut self, session_id: u64, sequence: u64) {
        if let Some(at) = self.sessions.get_mut(&session_id) {
            *at = (*at).max(sequence);
        }
    }

    /// Forgets a session the peer no longer has, so it is not retried on
    /// every reconnect.
    pub(crate) fn forget(&mut self, session_id: u64) {
        self.sessions.remove(&session_id);
    }
}

/// The shared handle both the read loop and the service hold.
pub(crate) type SharedDriven = std::sync::Arc<Mutex<Driven>>;

#[cfg(test)]
mod tests;
