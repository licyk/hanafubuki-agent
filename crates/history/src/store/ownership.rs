use crate::store::*;

pub(super) enum SessionClaim {
    Acquired,
    Owned,
    Busy,
}

impl FileAgentHistoryStore {
    fn try_lock_session(
        &self,
        session_id: AgentSessionId,
    ) -> Result<Option<FileLock>, AgentHistoryStoreError> {
        let path = self
            .inner
            .paths
            .root
            .join("writers")
            .join(format!("{session_id}.lock"));
        FileLock::try_exclusive(&path).map_err(io_error)
    }

    pub(super) fn try_claim_session(
        &self,
        session_id: AgentSessionId,
    ) -> Result<SessionClaim, AgentHistoryStoreError> {
        let mut owners = self.inner.session_owners.lock();
        if owners.contains_key(&session_id) {
            return Ok(SessionClaim::Owned);
        }
        let Some(owner) = self.try_lock_session(session_id)? else {
            return Ok(SessionClaim::Busy);
        };
        owners.insert(session_id, Arc::new(owner));
        Ok(SessionClaim::Acquired)
    }

    pub(in crate::store) fn claim_session(
        &self,
        session_id: AgentSessionId,
    ) -> Result<bool, AgentHistoryStoreError> {
        match self.try_claim_session(session_id)? {
            SessionClaim::Acquired => Ok(true),
            SessionClaim::Owned => Ok(false),
            SessionClaim::Busy => Err(in_use(session_id)),
        }
    }

    pub(super) fn another_writer(
        &self,
        session_id: AgentSessionId,
    ) -> Result<bool, AgentHistoryStoreError> {
        let owners = self.inner.session_owners.lock();
        Ok(!owners.contains_key(&session_id) && self.try_lock_session(session_id)?.is_none())
    }

    pub(super) fn check_session_access(
        &self,
        session_id: AgentSessionId,
    ) -> Result<(), AgentHistoryStoreError> {
        if self.another_writer(session_id)? {
            return Err(in_use(session_id));
        }
        Ok(())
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

fn in_use(session_id: AgentSessionId) -> AgentHistoryStoreError {
    AgentHistoryStoreError::Io(format!(
        "session {session_id} is in use by another Agent; exit that Agent or start a new session"
    ))
}
