use super::AgentApplicationService;
use hanafubuki_agent_contracts::extensions::{
    ActionCatalog, ActionContext, ActionId, ExtensionReport,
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
    ) -> Result<ExtensionReport, String> {
        self.host.ensure_started().await;
        self.host.actions.invoke(revision, id, context).await
    }
}
