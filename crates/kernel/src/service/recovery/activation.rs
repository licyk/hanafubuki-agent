use super::*;

impl AgentService {
    pub(in crate::service) fn ensure_session_loaded(
        &self,
        session_id: AgentSessionId,
        model: Arc<dyn ModelPort>,
    ) -> Result<(), AgentError> {
        self.inner.sessions.load_once(session_id, || {
            let store = &self.inner.history_store;
            let claimed = store
                .claim_session_for_activation(session_id)
                .map_err(history_store_error)?;
            let result = self.activate_persisted_session(session_id, model);
            if claimed && result.is_err() {
                store.release_session_claim(session_id);
            }
            result
        })
    }

    fn activate_persisted_session(
        &self,
        session_id: AgentSessionId,
        model: Arc<dyn ModelPort>,
    ) -> Result<(), AgentError> {
        let runtime = self.recovered_runtime(session_id)?;
        let model_context = self
            .inner
            .history_store
            .load_latest_model_context(session_id)
            .map_err(history_store_error)?;
        self.recover_session(
            crate::AgentRecoveredSession {
                runtime,
                model_context,
            },
            model,
            None,
        )
    }

    pub(in crate::service) fn recovered_runtime(
        &self,
        session_id: AgentSessionId,
    ) -> Result<PersistedAgentRuntimeState, AgentError> {
        self.inner
            .history_store
            .load_runtime_state(session_id)
            .map_err(|error| match error {
                AgentHistoryStoreError::NotFound {
                    session_id: missing,
                } if missing == session_id => AgentError::SessionNotFound,
                other => history_store_error(other),
            })
    }
}
