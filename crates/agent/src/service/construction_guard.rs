use hanafubuki_agent_foundation::background_worker::BackgroundWorkerGroup;

/// Stops the Agent's worker groups when its construction fails part-way:
/// the history store and the memory supervisor run threads in them before
/// the last steps can still fail, and a service that was never built has no
/// shutdown to stop them.
pub(super) struct StopWorkersUnlessBuilt {
    groups: Option<[BackgroundWorkerGroup; 2]>,
}

impl StopWorkersUnlessBuilt {
    pub(super) fn new(groups: [BackgroundWorkerGroup; 2]) -> Self {
        Self {
            groups: Some(groups),
        }
    }

    pub(super) fn built(mut self) {
        self.groups = None;
    }
}

impl Drop for StopWorkersUnlessBuilt {
    fn drop(&mut self) {
        let Some(groups) = self.groups.take() else {
            return;
        };
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        for group in groups {
            for diagnostic in group.shutdown(deadline) {
                log::warn!(
                    "a failed Agent construction left worker {} running: {}",
                    diagnostic.worker,
                    diagnostic.message
                );
            }
        }
    }
}
