//! The settings catalog: every setting the Agent has, as one description a
//! settings page renders without code of its own per setting
//! (site/content/docs/architecture.en.mdx, "The settings catalog").
//!
//! It is built each time it is read, from what each owner already exposes:
//! the configuration's sections ([`AgentConfig::settings_sections`]), the
//! options of every plugin row that has some (its descriptor's schema, a
//! section in the Plugins group) and the collections below, each a module
//! of its own that reads its records from its owner and runs its actions
//! through the owner's calls. An owner that cannot be read leaves its
//! collection empty with the reason, and the rest of the catalog stands.
//!
//! [`AgentConfig::settings_sections`]: hanafubuki_agent_config::AgentConfig::settings_sections

mod config_layers;
mod hook_definitions;
mod hooks;
mod layer_fields;
mod marketplaces;
mod mcp;
mod mcp_secrets;
mod model_policy;
mod package_defaults;
pub(super) use package_settings::written as written_package_settings;
mod package_settings;
mod packages;
mod plugin_mcp;
mod plugins;
mod profiles;
mod projects;
mod provider_models;
mod providers;
mod record;
mod remote_servers;
mod role_files;
mod roles;
mod sandbox;
mod skills;
mod threads;

use hanafubuki_agent_config::{
    SettingSource, SettingSpec, SettingState, SettingsGroup, SettingsSection, SettingsWrite,
    SettingsWriteOutcome,
};
use serde::Serialize;
use serde_json::Value;

use super::AgentApplicationService;
use crate::host::AgentPluginStatus;
pub use model_policy::reasoning_effort_choices;
pub use package_settings::package_setting_key;

pub use hanafubuki_agent_client_types::{SettingsCatalog, SettingsToolChoices};

impl AgentApplicationService {
    fn settings_tool_choices(&self) -> SettingsToolChoices {
        use hanafubuki_agent_contracts::{RegistryService, RESERVED_TOOL_NAMES};
        use hanafubuki_agent_kernel::CORE_PLUGINS;
        let registries = self.host.registries();
        let mut names =
            std::collections::BTreeSet::from_iter(RESERVED_TOOL_NAMES.map(String::from));
        names.extend(
            registries
                .tools
                .registry()
                .snapshot()
                .items()
                .map(|tool| tool.descriptor().name.flattened_alias()),
        );
        for source in registries.tool_sources.registry().snapshot().items() {
            names.extend(source.configuration_tool_names());
        }
        // The patterns `disabledTools` and a role's `tools.deny` take: each
        // plugin that is on, and each MCP server that is connected. The core
        // rows' tools are never in a plan, so they are not offered.
        let plugins = self
            .host
            .status()
            .into_iter()
            .filter(|plugin| plugin.enabled && !CORE_PLUGINS.contains(&plugin.name.as_str()))
            .map(|plugin| format!("plugin:{}", plugin.name))
            .collect();
        let mcp = self.mcp_application.mcp.listed_tool_names();
        let providers = mcp.keys().map(|id| format!("provider:mcp.{id}")).collect();
        SettingsToolChoices {
            agent: names.into_iter().collect(),
            plugins,
            providers,
            mcp,
        }
    }
}

pub use hanafubuki_agent_client_types::{
    SettingsAction, SettingsActionRequest, SettingsActionScope, SettingsCollection, SettingsRecord,
};

/// The values may hold a secret: only their keys are shown.
pub use hanafubuki_agent_client_types::SettingsActionOutcome;

impl AgentApplicationService {
    /// Every setting: the configuration's sections, the plugins' options
    /// and the collections, read now. A host's configuration has neither
    /// the standalone sections nor the profiles and projects.
    pub async fn settings_catalog(&self) -> Result<SettingsCatalog, String> {
        let config = self.config.clone();
        let mut sections = hanafubuki_agent_foundation::blocking::run_blocking_operation(
            self.blocking.as_ref(),
            "agent settings catalog worker",
            move || config.settings_sections(),
        )
        .await??;
        let statuses = self.plugin_status();
        let registry = self.provider_registry_snapshot().await;
        let provider_kind = registry.as_ref().ok().map(model_policy::provider_kind);
        sections.extend(
            self.plugin_option_sections(&statuses, provider_kind.as_ref())
                .await?,
        );
        if let Ok(packages) = self.packages().await {
            sections.extend(package_settings::sections(&packages));
        }
        let mut collections = vec![
            providers::collection(self).await,
            provider_models::collection(self).await,
            model_policy::collection(self, registry).await,
            mcp::collection(self).await,
            mcp_secrets::collection(self).await,
            plugin_mcp::collection(self).await,
            remote_servers::collection(self).await,
            plugins::collection(&statuses),
            packages::collection(self).await,
            package_defaults::collection(self).await,
            marketplaces::collection(self).await,
            skills::collection(self),
            sandbox::collection(self),
            hooks::collection(self).await,
            roles::collection(self).await,
            role_files::collection(self).await,
        ];
        collections.extend(threads::collections(self).await);
        if self.config.is_layered() {
            collections.push(profiles::collection(self).await);
            collections.push(config_layers::collection(self).await);
            collections.push(projects::collection(self).await);
        }
        Ok(SettingsCatalog {
            tool_choices: self.settings_tool_choices(),
            sections,
            collections,
        })
    }

    /// Applies the standalone CLI key grammar, including profile and project tables, to the running service.
    pub async fn set_standalone_value(&self, key: &str, value: Value) -> Result<(), String> {
        use hanafubuki_agent_config::{
            PackageSettingKey, PluginOptionKey, SettingChange, SettingWriteOp,
        };
        if !self.config.is_layered() {
            return Err("the host manages its own configuration".into());
        }
        if PackageSettingKey::parse(key)?.is_some() || PluginOptionKey::parse(key)?.is_some() {
            self.write_setting_values(SettingsWrite {
                changes: vec![SettingChange {
                    key: key.into(),
                    op: SettingWriteOp::Set(value),
                }],
            })
            .await?;
        } else {
            let config = self.config.clone();
            let key = key.to_string();
            hanafubuki_agent_foundation::blocking::run_blocking_operation(
                self.blocking.as_ref(),
                "write standalone configuration",
                move || config.set_user_json(&key, value),
            )
            .await??;
            self.apply_saved_network_settings().await;
            self.memory.signal_scan(None);
        }
        Ok(())
    }

    /// Writes settings by key, as a whole or not at all: a setting of
    /// `config.toml` or a plugin's option (`pluginOptions.<plugin>.<key>`),
    /// each checked against its spec
    /// ([`hanafubuki_agent_config::AgentConfig::write_values`]). The
    /// plugins then take the settings, and a memory scan is signalled. A
    /// code plugin's settings (`plugins."<id>".settings.<key>`) are written
    /// on their own, one plugin's at a time, through
    /// [`Self::set_package_settings`].
    pub async fn write_setting_values(
        &self,
        write: SettingsWrite,
    ) -> Result<SettingsWriteOutcome, String> {
        if let Some(outcome) = package_settings::write(self, &write).await {
            return outcome;
        }
        let config = self.config.clone();
        let options = self.host.option_schemas();
        let disabled_tools_written = write
            .changes
            .iter()
            .any(|change| change.key == "disabledTools");
        let outcome = hanafubuki_agent_foundation::blocking::run_blocking_operation(
            self.blocking.as_ref(),
            "agent settings values write worker",
            move || config.write_values_with_options(&write, &options),
        )
        .await??;
        self.apply_saved_network_settings().await;
        self.memory.signal_scan(None);
        if disabled_tools_written {
            self.refresh_session_scopes().await;
        }
        Ok(outcome)
    }

    /// Runs `request.action` on a collection of the catalog, through the
    /// calls of the collection's owner.
    pub async fn run_settings_action(
        &self,
        request: SettingsActionRequest,
    ) -> Result<SettingsActionOutcome, String> {
        match request.collection.as_str() {
            threads::NODES | threads::PEERS => threads::run(self, request).await,
            providers::ID => providers::run(self, request).await,
            provider_models::ID => provider_models::run(self, request).await,
            model_policy::ID => model_policy::run(self, request).await,
            mcp::ID => mcp::run(self, request).await,
            mcp_secrets::ID => mcp_secrets::run(self, request).await,
            plugin_mcp::ID => plugin_mcp::run(self, request).await,
            remote_servers::ID => remote_servers::run(self, request).await,
            plugins::ID => plugins::run(self, request).await,
            packages::ID => packages::run(self, request).await,
            package_defaults::ID => package_defaults::run(self, request).await,
            marketplaces::ID => marketplaces::run(self, request).await,
            skills::ID => skills::run(self, request),
            sandbox::ID => sandbox::run(self, request).await,
            hooks::ID => hooks::run(self, request).await,
            roles::ID => roles::run(self, request).await,
            role_files::ID => role_files::run(self, request).await,
            config_layers::ID if self.config.is_layered() => {
                config_layers::run(self, request).await
            }
            profiles::ID if self.config.is_layered() => profiles::run(self, request).await,
            projects::ID if self.config.is_layered() => projects::run(self, request).await,
            other => Err(format!("there is no settings collection `{other}`")),
        }
    }

    /// A section per plugin row that has options, in mount order, its keys
    /// the options' full keys (`pluginOptions.<row>.<key>`).
    async fn plugin_option_sections(
        &self,
        statuses: &[AgentPluginStatus],
        provider_kind: Option<&hanafubuki_agent_config::SettingKind>,
    ) -> Result<Vec<SettingsSection>, String> {
        let config = self.config.clone();
        let sources = hanafubuki_agent_foundation::blocking::run_blocking_operation(
            self.blocking.as_ref(),
            "agent settings sources worker",
            move || config.setting_sources(),
        )
        .await??;
        let sections = statuses
            .iter()
            .filter_map(|status| Some((status, status.options.as_ref()?)))
            .enumerate()
            .map(|(index, (status, options))| {
                let key = |option: &str| format!("pluginOptions.{}.{option}", status.name);
                let settings = options
                    .schema
                    .options
                    .iter()
                    .map(|spec| SettingSpec {
                        key: key(&spec.key),
                        kind: match (&spec.picker, provider_kind) {
                            (
                                Some(hanafubuki_agent_config::SettingPicker::Provider),
                                Some(kind),
                            ) => kind.clone(),
                            _ => spec.kind.clone(),
                        },
                        ..spec.clone()
                    })
                    .collect();
                let values = options
                    .values
                    .iter()
                    .map(|option| {
                        let key = key(&option.key);
                        let mention = format!(": {key} ");
                        SettingState {
                            secret_set: false,
                            value: option.value.clone(),
                            source: sources.get(&key).cloned().unwrap_or(SettingSource::Default),
                            issue: options
                                .issues
                                .iter()
                                .find(|issue| issue.contains(&mention))
                                .cloned(),
                            key,
                        }
                    })
                    .collect();
                SettingsSection {
                    id: format!("pluginOptions.{}", status.name),
                    title: status.name.clone(),
                    group: SettingsGroup::Plugins,
                    order: u16::try_from(index * 10).unwrap_or(u16::MAX),
                    settings,
                    values,
                }
            })
            .collect();
        Ok(sections)
    }
}

const ADD: &str = "add";
const SAVE: &str = "save";
const DELETE: &str = "delete";

/// A value's serialized name (`active`, `chat_completions`).
fn name_of<T: Serialize>(value: &T) -> String {
    match serde_json::to_value(value) {
        Ok(Value::String(name)) => name,
        _ => String::new(),
    }
}
