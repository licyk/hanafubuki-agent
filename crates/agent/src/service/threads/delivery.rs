use super::*;
use hanafubuki_agent_kernel::{
    AgentThreadOrigin, AgentWakePolicy, AgentWakeQueued, AgentWakeSource,
};

impl ThreadSessions {
    pub(crate) async fn destination(
        &self,
        access: &ThreadAccess,
        id: AgentSessionId,
    ) -> Result<ThreadView> {
        if access.is_self(id) {
            return Err(failed("Choose a different thread"));
        }
        let (service, scope) = (self.clone(), access.clone());
        self.blocking
            .run("inspect thread destination", move || {
                let observed = service.observe(&scope, id, None)?;
                if observed.other_writer {
                    return Err(failed(
                        "Another Agent owns this session. Choose its paired peer explicitly.",
                    ));
                }
                service.view(&observed, None)
            })
            .await?
    }

    pub(crate) async fn send(
        &self,
        mut destination: ThreadView,
        origin: AgentThreadOrigin,
        text: String,
        cancel: &CancellationToken,
    ) -> Result<ThreadView> {
        let id = AgentSessionId::new(destination.address.thread_id);
        if destination.state == ThreadState::Archived {
            return Err(failed("Restore the archived thread before sending"));
        }
        if !self.driver.wakes_on_background_tasks() {
            return Err(disabled());
        }
        if cancel.is_cancelled() {
            return Err(AgentToolError::Cancelled);
        }
        // A busy turn owns its model transport. Never select another
        // provider or interrupt its interaction when enqueueing work.
        let driver = self.driver.clone();
        let activate = self
            .blocking
            .run("inspect target activation", move || {
                driver.loaded_snapshot(id).map_or(true, |s| {
                    s.wake_policy == AgentWakePolicy::Off
                        && s.turn.is_none_or(|t| t.phase.is_terminal())
                })
            })
            .await?;
        if activate {
            self.driver
                .activate_provider_session(id)
                .await
                .map_err(failed)?;
        }
        self.driver
            .workspace_roots_async(id)
            .await
            .map_err(failed)?;
        if !self.driver.wakes_on_background_tasks() {
            return Err(disabled());
        }
        if cancel.is_cancelled() {
            return Err(AgentToolError::Cancelled);
        }
        let sender = (origin.node_id.clone(), origin.thread_id);
        let operation_id = origin.operation_id.clone();
        let queued = self
            .driver
            .enqueue_wake_event(id, AgentWakeSource::ThreadMessage { origin, text })
            .await
            .map_err(failed)?;
        let delivery = match queued {
            AgentWakeQueued::Waiting => Delivery::Queued,
            AgentWakeQueued::Delivering => Delivery::Delivering,
            AgentWakeQueued::Disabled => return Err(disabled()),
        };
        // A retried operation may already have been consumed. Capture the
        // cursor after commit. A failed refresh cannot undo acceptance.
        let service = self.clone();
        let operation = operation_id.clone();
        let refreshed = self
            .blocking
            .run("inspect committed thread message", move || {
                let observed = service
                    .core
                    .observe_thread(
                        id,
                        Some(AgentThreadOperation {
                            node_id: sender.0.as_deref(),
                            thread_id: sender.1,
                            operation_id: &operation,
                        }),
                    )
                    .ok()?;
                observed.receipt.as_ref()?;
                service.view(&observed, Some(&operation)).ok()
            })
            .await;
        if let Ok(Some(view)) = refreshed {
            return Ok(view);
        }
        destination.cursor.clear();
        destination.receipt = Some(ThreadReceipt {
            operation_id,
            delivery,
            turn_id: None,
        });
        Ok(destination)
    }
}

fn disabled() -> AgentToolError {
    failed("The receiving Agent has wakeOnBackgroundTasks disabled")
}
