//! Links owned by an embedding host. Publication belongs to one Agent
//! lifetime, while the user's settings and grants survive suspension.

use std::path::PathBuf;

use super::{plugin_id, AgentApplicationService, AgentPackageChangeKind, AgentPackageStatus};
use crate::AgentContributionSource;

impl AgentApplicationService {
    /// Link or refresh one contribution. A disabled package stays disabled.
    pub async fn publish_managed_package(
        &self,
        id: &str,
        path: PathBuf,
        source: AgentContributionSource,
    ) -> Result<AgentPackageStatus, String> {
        let id = plugin_id(id)?;
        let plugin = id.clone();
        let result = async {
            self.with_packages("publish managed package", move |packages, _| {
                packages
                    .store()
                    .link_managed_directory(&path, &plugin, source.clone())
                    .map_err(|error| error.to_string())?;
                packages.publish(plugin, source);
                Ok(())
            })
            .await?;
            self.reload_packages().await?;
            self.installed_status(&id.key()).await
        }
        .await;
        self.report_change(Some(&id), AgentPackageChangeKind::Installed, result)
    }

    /// Withdraw one source without changing the user's enablement, settings
    /// or grants. Returns false when the source was not publishing this id.
    pub async fn suspend_managed_package(
        &self,
        id: &str,
        source: &AgentContributionSource,
    ) -> Result<bool, String> {
        let id = plugin_id(id)?;
        if !self.packages.unpublish(&id, Some(source)) {
            return Ok(false);
        }
        self.reload_packages().await?;
        Ok(true)
    }
}
