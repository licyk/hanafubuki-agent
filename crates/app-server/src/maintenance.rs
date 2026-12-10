//! Operations supplied by the hosting installation.
use hanafubuki_agent_app_server_protocol::maintenance::{MaintenanceAction, MaintenanceReport};

pub type ServerMaintenance =
    std::sync::Arc<dyn Fn(MaintenanceAction) -> Result<MaintenanceReport, String> + Send + Sync>;
