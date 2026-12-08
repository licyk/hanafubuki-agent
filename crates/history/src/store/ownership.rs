use crate::store::*;

impl FileAgentHistoryStore {
    pub(in crate::store) fn try_claim_session(
        &self,
        session_id: AgentSessionId,
    ) -> Result<bool, AgentHistoryStoreError> {
        let mut owners = self.inner.session_owners.lock();
        if owners.contains_key(&session_id) {
            return Ok(true);
        }
        let path = self
            .inner
            .paths
            .root
            .join("writers")
            .join(format!("{session_id}.lock"));
        let Some(owner) = FileLock::try_exclusive(&path).map_err(io_error)? else {
            return Ok(false);
        };
        owners.insert(session_id, Arc::new(owner));
        Ok(true)
    }

    pub(in crate::store) fn claim_session(
        &self,
        session_id: AgentSessionId,
    ) -> Result<(), AgentHistoryStoreError> {
        if self.try_claim_session(session_id)? {
            Ok(())
        } else {
            Err(AgentHistoryStoreError::Io(format!(
                "session {session_id} is in use by another Agent; exit that Agent or start a new session"
            )))
        }
    }

    /// Gives the session up, so another store may claim it: the lock file's
    /// descriptor is dropped, which releases the advisory lock even when the
    /// file stays. A store that loads a session only to find it cannot use
    /// it (a quarantined recovery) gives it up rather than keeping every
    /// other Agent out of it for this run.
    pub(in crate::store) fn release_session(&self, session_id: AgentSessionId) {
        self.inner.session_owners.lock().remove(&session_id);
    }
}
