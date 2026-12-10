//! Typed management writes that return the domain result needed by standalone clients.
use hanafubuki_agent::{
    AgentApplicationService, AgentModelPolicyWriteRequest, AgentPackageSource,
    AgentProviderDeleteRequest, AgentProviderWriteRequest, LocalSkillInstallRequest,
    MarketplaceAddRequest, McpServerDeleteRequest, McpServerId, McpServerWriteRequest, SkillId,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Serialize, Deserialize)]
#[serde(
    tag = "action",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum ManagementAction {
    SetConfig {
        key: String,
        value: Value,
    },
    WriteProvider {
        request: AgentProviderWriteRequest,
    },
    DeleteProvider {
        request: AgentProviderDeleteRequest,
    },
    SetModelPolicy {
        request: AgentModelPolicyWriteRequest,
    },
    WriteMcp {
        request: McpServerWriteRequest,
    },
    DeleteMcp {
        request: McpServerDeleteRequest,
    },
    ConnectMcp {
        id: McpServerId,
    },
    InstallSkill {
        request: LocalSkillInstallRequest,
    },
    DeleteSkill {
        id: SkillId,
    },
    InstallPackage {
        source: AgentPackageSource,
    },
    UpdatePackage {
        id: String,
    },
    UninstallPackage {
        id: String,
        purge_data: bool,
    },
    EnablePackage {
        id: String,
        enabled: bool,
    },
    RetryPackage {
        id: String,
    },
    AddMarketplace {
        request: MarketplaceAddRequest,
    },
    UpgradeMarketplace {
        name: Option<String>,
    },
    RemoveMarketplace {
        name: String,
    },
}

impl ManagementAction {
    pub async fn apply(self, agent: &AgentApplicationService) -> Result<Value, String> {
        match self {
            Self::SetConfig { key, value } => {
                agent.set_standalone_value(&key, value).await?;
                Ok(Value::Null)
            }
            Self::WriteProvider { request } => {
                agent.write_provider(request).await?;
                Ok(Value::Null)
            }
            Self::DeleteProvider { request } => {
                agent.delete_provider(request).await?;
                Ok(Value::Null)
            }
            Self::SetModelPolicy { request } => {
                agent.write_model_policy(request).await?;
                Ok(Value::Null)
            }
            Self::WriteMcp { request } => {
                agent.mcp_write_server(request).await?;
                Ok(Value::Null)
            }
            Self::DeleteMcp { request } => {
                agent.mcp_delete_server(request).await?;
                Ok(Value::Null)
            }
            Self::ConnectMcp { id } => {
                agent.mcp_connect(id).await?;
                Ok(Value::Null)
            }
            Self::InstallSkill { request } => encode(agent.install_local_skill(request)?),
            Self::DeleteSkill { id } => {
                agent.delete_skill(&id)?;
                Ok(Value::Null)
            }
            Self::InstallPackage { source } => {
                let mut install = agent.install_package(source).await?;
                install.package.hide_secret_settings();
                encode(install)
            }
            Self::UpdatePackage { id } => {
                let mut install = agent.update_package(&id).await?;
                install.package.hide_secret_settings();
                encode(install)
            }
            Self::UninstallPackage { id, purge_data } => {
                encode(agent.uninstall_package(&id, purge_data).await?)
            }
            Self::EnablePackage { id, enabled } => {
                let mut package = agent.set_package_enabled(&id, enabled).await?;
                package.hide_secret_settings();
                encode(package)
            }
            Self::RetryPackage { id } => {
                let mut package = agent.retry_package(&id).await?;
                package.hide_secret_settings();
                encode(package)
            }
            Self::AddMarketplace { request } => encode(agent.add_marketplace(request).await?),
            Self::UpgradeMarketplace { name } => encode(agent.upgrade_marketplace(name).await?),
            Self::RemoveMarketplace { name } => {
                agent.remove_marketplace(&name).await?;
                Ok(Value::Null)
            }
        }
    }
}
fn encode(value: impl Serialize) -> Result<Value, String> {
    serde_json::to_value(value).map_err(|e| e.to_string())
}

pub type ProviderRegistry = hanafubuki_agent_app_server_protocol::settings::ProviderRegistryView<
    hanafubuki_agent::AgentModelPolicySettings,
    hanafubuki_agent::AgentModelProtocol,
    hanafubuki_agent::AgentModelOverrideSettings,
>;
pub fn provider_registry_view(
    registry: hanafubuki_agent::AgentProviderRegistrySnapshot,
) -> ProviderRegistry {
    use hanafubuki_agent_app_server_protocol::settings::{ProviderRegistryView, ProviderView};
    ProviderRegistryView {
        revision: registry.revision,
        default_provider_id: registry.default_provider_id,
        model_policy: registry.model_policy,
        providers: registry
            .providers
            .into_iter()
            .map(|p| ProviderView {
                id: p.id,
                display_name: p.display_name,
                enabled: p.enabled,
                protocol: p.protocol,
                base_url: p.base_url,
                token_configured: p.api_token.is_some(),
                request_header_names: p.request_headers.into_iter().map(|h| h.name).collect(),
                models: p.models,
            })
            .collect(),
    }
}
