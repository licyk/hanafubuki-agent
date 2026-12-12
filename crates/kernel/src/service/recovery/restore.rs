use super::*;

impl AgentService {
    pub fn recover_sessions(&self) -> Result<crate::AgentRecoveryReport, AgentError> {
        self.recover_sessions_with_model(Arc::new(UnavailableRecoveredModel))
    }

    /// `recover_sessions`, with `model` as the recovered sessions' model.
    #[cfg(any(test, feature = "test-support"))]
    pub fn recover_sessions_with_test_model(
        &self,
        model: Arc<dyn ModelPort>,
    ) -> Result<crate::AgentRecoveryReport, AgentError> {
        self.recover_sessions_with_model(model)
    }

    /// Loads every recoverable session, oldest id first, settling what the
    /// previous process left running. A session that fails to load,
    /// validate or settle is quarantined: logged, listed in the report and
    /// left untouched on disk, while the others still load. Only a failure
    /// to read the store's index fails recovery as a whole.
    fn recover_sessions_with_model(
        &self,
        model: Arc<dyn ModelPort>,
    ) -> Result<crate::AgentRecoveryReport, AgentError> {
        let mut persisted = self
            .inner
            .history_store
            .load_recovery_candidates()
            .map_err(history_store_error)?;
        persisted.sort_by_key(|candidate| match candidate {
            Ok(session) => session.runtime.id,
            Err(failure) => failure.session_id,
        });
        if !self.inner.sessions.is_empty() {
            return Err(AgentError::Persistence(
                "Agent recovery must run before sessions are created".to_string(),
            ));
        }
        let mut seen = HashSet::new();
        let mut report = crate::AgentRecoveryReport::default();
        for candidate in persisted {
            let (session_id, outcome) = match candidate {
                Ok(recovered) => {
                    let session_id = recovered.runtime.id;
                    let outcome = if seen.insert(session_id) {
                        self.recover_session(recovered, model.clone(), Some(&mut report))
                    } else {
                        Err(AgentError::Persistence(format!(
                            "duplicate Agent session {session_id}"
                        )))
                    };
                    (session_id, outcome)
                }
                Err(failure) => (failure.session_id, Err(history_store_error(failure.error))),
            };
            match outcome {
                Ok(()) => report.restored = report.restored.saturating_add(1),
                Err(error) => {
                    log::error!(
                        "Agent session {session_id} quarantined: recovery failed, its files are kept: {error}"
                    );
                    report.quarantined.push(crate::AgentQuarantinedSession {
                        session_id,
                        reason: error.to_string(),
                    });
                    // The load claimed the session; a quarantined one is
                    // never loaded here, so holding it would refuse it to
                    // every other Agent until this process exits.
                    self.inner.history_store.release_session_claim(session_id);
                }
            }
        }
        Ok(report)
    }

    /// A session skipped at startup can still have unfinished work when
    /// its former writer exits. Settle it before exposing the cell to clients.
    pub(super) fn recover_session(
        &self,
        mut recovered: crate::AgentRecoveredSession,
        model: Arc<dyn ModelPort>,
        report: Option<&mut crate::AgentRecoveryReport>,
    ) -> Result<(), AgentError> {
        let contents = history_contents(&recovered.model_context);
        self.validate_persisted_session(
            &mut recovered.runtime,
            &recovered.model_context,
            &contents,
        )?;
        let session_id = recovered.runtime.id;
        let recover = report.is_some() || recovered.runtime.needs_recovery();
        if recover {
            validate_recoverable_turn(&recovered.runtime)?;
        }
        let interrupted = report
            .as_ref()
            .map(|_| interrupted_work(&recovered.runtime));
        let mut record =
            self.persisted_record(recovered.runtime, recovered.model_context, &contents, model);
        let repaired = recover && repair_after_restart(&mut record)?;
        self.advance_recovered_ids(&record);
        let cell = Arc::new(SessionCell::new(record));
        if repaired {
            self.persist_current_conversation(&cell, false)?;
        }
        self.inner.sessions.publish(cell, &self.inner.accepting)?;
        if let Some((report, (turn, executions))) = report.zip(interrupted) {
            if turn {
                report.interrupted_turns.push(session_id);
            }
            report.interrupted_executions.extend(executions);
        }
        Ok(())
    }
}

fn interrupted_work(
    runtime: &PersistedAgentRuntimeState,
) -> (bool, Vec<crate::AgentInterruptedExecution>) {
    let interrupted = runtime
        .turn
        .as_ref()
        .is_some_and(|turn| !turn.phase.is_terminal());
    let executions = runtime
        .activities
        .iter()
        .filter(|activity| !activity.phase.is_terminal())
        .filter_map(|activity| {
            let execution = activity.execution.as_ref()?;
            let call_id = execution.initiating_call_id.as_deref()?;
            if crate::service::tool_execution::is_user_shell_call_id(call_id) {
                return None;
            }
            (!execution.status.is_terminal()).then(|| crate::AgentInterruptedExecution {
                session_id: runtime.id,
                execution_id: execution.execution_id,
                command: activity.presentation.subject.clone().unwrap_or_default(),
            })
        })
        .collect();
    (interrupted, executions)
}

/// What only a restart may find: a turn from another generation, steering
/// with an invalid host context, or an archived session with a running turn.
fn validate_recoverable_turn(session: &PersistedAgentRuntimeState) -> Result<(), AgentError> {
    let Some(turn) = session.turn.as_ref() else {
        return Ok(());
    };
    if turn.generation != session.generation {
        return Err(AgentError::Persistence(format!(
            "Agent session {} has a turn from a different generation",
            session.id
        )));
    }
    for input in &turn.pending_steering {
        if let Some(context) = input.host_context.as_ref() {
            validate_host_context(context)?;
        }
    }
    if session.lifecycle == AgentSessionLifecycle::Archived && !turn.phase.is_terminal() {
        return Err(AgentError::Persistence(format!(
            "archived Agent session {} has a non-terminal turn",
            session.id
        )));
    }
    Ok(())
}
