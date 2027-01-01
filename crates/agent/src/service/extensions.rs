use super::AgentApplicationService;
use hanafubuki_agent_contracts::extensions::{
    ActionCatalog, ActionContext, ActionId, ActionOutcome, StatusWidgetCatalog,
};
use hanafubuki_agent_contracts::RegistryService;

impl AgentApplicationService {
    pub async fn extension_catalog(&self) -> ActionCatalog {
        self.host.ensure_started().await;
        self.host.actions.catalog()
    }

    pub fn subscribe_extensions(&self) -> tokio::sync::watch::Receiver<u64> {
        self.host.actions.registry().subscribe()
    }

    pub async fn invoke_extension(
        &self,
        revision: u64,
        id: &ActionId,
        context: ActionContext,
    ) -> Result<ActionOutcome, String> {
        self.host.ensure_started().await;
        self.host.actions.invoke(revision, id, context).await
    }

    pub async fn status_widgets(&self) -> StatusWidgetCatalog {
        self.host.ensure_started().await;
        self.host.status_widgets.catalog()
    }

    pub fn subscribe_status_widgets(&self) -> tokio::sync::watch::Receiver<u64> {
        self.host.status_widgets.subscribe()
    }

    pub fn package_logs(&self, id: &str) -> Option<String> {
        self.packages.guests().logs(id)
    }

    pub fn subscribe_package_logs(
        &self,
        id: &str,
    ) -> Option<tokio::sync::broadcast::Receiver<String>> {
        self.packages.guests().subscribe_logs(id)
    }
}
