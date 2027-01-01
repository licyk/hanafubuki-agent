use super::{decode, Admin};
use hanafubuki_agent::{
    AgentMarketplace, AgentMarketplaceAdded, AgentMarketplaceUpgrade, AgentPackageInstall,
    AgentPackageSource, AgentPackageStatus, AgentPackageUninstall, AgentPluginOverview,
    AgentPluginStatus, MarketplaceAddRequest, PackagePermissions,
};
use hanafubuki_agent_app_server::ManagementAction;
impl Admin {
    pub(crate) async fn listing(&self) -> Result<AgentPluginOverview, String> {
        match self {
            Self::Embedded(h) => h.plugin_overview().await,
            Self::Daemon { service, .. } => decode(service.packages().await?),
        }
    }
    pub(crate) async fn plugin_status(&self) -> Result<Vec<AgentPluginStatus>, String> {
        match self {
            Self::Embedded(h) => Ok(h.plugin_status()),
            Self::Daemon { service, .. } => decode(service.plugins_status().await?),
        }
    }
    pub(crate) async fn grant_package_permissions(
        &self,
        id: &str,
        p: PackagePermissions,
    ) -> Result<(), String> {
        match self {
            Self::Embedded(h) => h.grant_package_permissions(id, p).await,
            Self::Daemon { service, .. } => {
                service
                    .grant_package_permissions(
                        id,
                        serde_json::to_value(p).map_err(|e| e.to_string())?,
                    )
                    .await
            }
        }
    }
    pub(crate) async fn set_package_settings(
        &self,
        id: &str,
        v: serde_json::Value,
    ) -> Result<(), String> {
        match self {
            Self::Embedded(h) => h.set_package_settings(id, v).await,
            Self::Daemon { service, .. } => service.set_package_settings(id, v, false).await,
        }
    }
    pub(crate) async fn package(&self, id: &str) -> Result<Option<AgentPackageStatus>, String> {
        match self {
            Self::Embedded(h) => h.package(id).await,
            Self::Daemon { .. } => Ok(self
                .listing()
                .await?
                .packages
                .into_iter()
                .find(|p| p.id == id)),
        }
    }
    pub(crate) async fn marketplaces(&self) -> Result<Vec<AgentMarketplace>, String> {
        match self {
            Self::Embedded(h) => h.marketplaces().await,
            Self::Daemon { .. } => Ok(self.listing().await?.marketplaces),
        }
    }
    pub(crate) async fn install_package(
        &self,
        source: AgentPackageSource,
    ) -> Result<AgentPackageInstall, String> {
        self.apply(ManagementAction::InstallPackage { source })
            .await
    }
    pub(crate) async fn update_package(&self, id: &str) -> Result<AgentPackageInstall, String> {
        self.apply(ManagementAction::UpdatePackage { id: id.into() })
            .await
    }
    pub(crate) async fn uninstall_package(
        &self,
        id: &str,
        purge_data: bool,
    ) -> Result<AgentPackageUninstall, String> {
        self.apply(ManagementAction::UninstallPackage {
            id: id.into(),
            purge_data,
        })
        .await
    }
    pub(crate) async fn set_package_enabled(
        &self,
        id: &str,
        enabled: bool,
    ) -> Result<AgentPackageStatus, String> {
        self.apply(ManagementAction::EnablePackage {
            id: id.into(),
            enabled,
        })
        .await
    }
    pub(crate) async fn retry_package(&self, id: &str) -> Result<AgentPackageStatus, String> {
        self.apply(ManagementAction::RetryPackage { id: id.into() })
            .await
    }
    pub(crate) async fn add_marketplace(
        &self,
        request: MarketplaceAddRequest,
    ) -> Result<AgentMarketplaceAdded, String> {
        self.apply(ManagementAction::AddMarketplace { request })
            .await
    }
    pub(crate) async fn upgrade_marketplace(
        &self,
        name: Option<String>,
    ) -> Result<Vec<AgentMarketplaceUpgrade>, String> {
        self.apply(ManagementAction::UpgradeMarketplace { name })
            .await
    }
    pub(crate) async fn remove_marketplace(&self, name: &str) -> Result<(), String> {
        self.apply(ManagementAction::RemoveMarketplace { name: name.into() })
            .await
    }
    pub(crate) async fn package_logs(&self, id: &str) -> Result<Option<String>, String> {
        match self {
            Self::Embedded(h) => Ok(h.package_logs(id)),
            Self::Daemon { .. } => Ok(self
                .package(id)
                .await?
                .and_then(|pkg| pkg.guest.map(|g| g.status.stderr_tail))),
        }
    }
    pub(crate) fn subscribe_package_logs(
        &self,
        id: &str,
    ) -> Option<tokio::sync::broadcast::Receiver<String>> {
        match self {
            Self::Embedded(h) => h.subscribe_package_logs(id),
            Self::Daemon { .. } => None,
        }
    }
}
