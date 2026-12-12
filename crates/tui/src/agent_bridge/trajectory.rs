use super::AgentBridge;
use crate::plugins::trajectory::Client;
impl AgentBridge {
    pub(crate) fn supports_trajectory(&self) -> bool {
        self.backend.supports_trajectory()
    }

    pub(crate) fn trajectory_client(&self) -> Result<Client, String> {
        let session = self.session_id().ok_or_else(|| {
            "Start or resume a conversation to inspect its trajectory.".to_string()
        })?;
        if !self.supports_trajectory() {
            return Err(
                "This server does not support trajectories. Update the server to enable this view."
                    .into(),
            );
        }
        Ok(Client {
            backend: self.backend.clone(),
            session,
            io: self.io.handle().clone(),
            events: self.app_event_tx.untagged().for_backend(&self.backend),
        })
    }
}
