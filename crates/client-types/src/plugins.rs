use hanafubuki_agent_host::ModuleGroup;
use hanafubuki_agent_host::ModuleLock as AgentPluginLock;
use hanafubuki_agent_host::ModuleRestart;
use hanafubuki_agent_host::ModuleState as AgentPluginState;
use hanafubuki_agent_packages::GuestStatus;
use hanafubuki_agent_packages::ManifestFormat;
use hanafubuki_agent_packages::MarketplaceSourceType;
use hanafubuki_agent_packages::PackagePermissions;
use hanafubuki_agent_packages::PackageSource;
use hanafubuki_agent_packages::PluginOptionSchema;
use hanafubuki_agent_packages::ResolvedPluginOption;
use hanafubuki_agent_packages::ResolvedPluginOptions;
use hanafubuki_agent_packages::RuntimeKind;
use serde::Deserialize;
use serde::Serialize;
use serde_json::Map;
use serde_json::Value;
use std::path::PathBuf;

/// A marketplace the user added (`[marketplaces]`), with its plugins.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentMarketplace {
    pub name: String,
    /// The name its manifest gives a person.
    pub display_name: Option<String>,
    pub source_type: MarketplaceSourceType,
    /// A git URL, or a local marketplace's directory.
    pub source: String,
    pub ref_name: Option<String>,
    pub sparse_paths: Vec<String>,
    /// Off turns off every package from it.
    pub enabled: bool,
    pub last_updated: Option<String>,
    pub last_revision: Option<String>,
    /// Where its manifest is read: the directory, or the checkout of a git
    /// marketplace.
    pub root: PathBuf,
    pub plugins: Vec<AgentMarketplacePlugin>,
    /// The entries its manifest has that cannot be used.
    pub issues: Vec<String>,
    /// Why it cannot be read at all; it lists no plugins then.
    pub error: Option<String>,
}

/// A plugin a marketplace offers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentMarketplacePlugin {
    /// `<plugin>@<marketplace>`.
    pub id: String,
    pub name: String,
    pub display_name: String,
    pub description: Option<String>,
    /// A local source's manifest's version.
    pub version: Option<String>,
    /// The marketplace lets it be installed.
    pub installable: bool,
    pub installed: bool,
    /// Installed and on.
    pub enabled: bool,
}

/// One installed package: whether it is on, what it contributes and what
/// is wrong with it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentPackageStatus {
    /// `<plugin>@<marketplace>`.
    pub id: String,
    pub version: String,
    /// Its manifest's format; `None` when the manifest does not read.
    pub format: Option<ManifestFormat>,
    pub display_name: String,
    pub description: Option<String>,
    /// Where it was installed from (a directory, or a marketplace entry's
    /// source), or the directory it is linked to; `None` when the install
    /// record has no entry for it.
    pub source: Option<PackageSource>,
    pub enabled: bool,
    /// Allowed by the user, outside safe mode and published by its owner.
    #[serde(default)]
    pub active: bool,
    /// What it contributes while it is on.
    pub content: AgentPackageContent,
    /// The keys of its hooks that do not run until they are trusted (new,
    /// or changed since, or in a package whose contents changed since).
    pub hooks_to_trust: Vec<String>,
    /// Its code, for a package in this project's format with a runtime.
    pub guest: Option<AgentPackageGuest>,
    /// What could not be read or used: its manifest's fields, its
    /// components, an MCP server that gives way to another of its name.
    pub issues: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentPackageContent {
    #[serde(default)]
    pub actions: Vec<String>,
    /// The ids of its Skills (`plugin:<id>:<path>`).
    pub skills: Vec<String>,
    /// The names of its MCP servers that run.
    pub mcp_servers: Vec<String>,
    /// The keys of its hooks.
    pub hooks: Vec<String>,
    /// The names of its roles (`<plugin>:<role>`), usable or not.
    pub roles: Vec<String>,
}

/// A code package's guest: what it may reach and how it runs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentPackageGuest {
    /// What runs its code: a process, or a WebAssembly module, which
    /// reaches nothing outside itself and needs no grant.
    pub runtime: RuntimeKind,
    /// What its manifest asks for, which a process guest needs granted to
    /// start (nothing, for a WASM guest).
    pub permissions: PackagePermissions,
    /// What the user granted; none before a grant.
    pub granted_permissions: Option<PackagePermissions>,
    /// Its state, why it is not running, how its last process ended and
    /// the end of its stderr.
    pub status: GuestStatus,
    /// Its settings (`[plugins."<id>"].settings`) as its guest receives
    /// them: checked against its `options`, so a value that did not fit is
    /// its default here, or left out.
    pub settings: Map<String, Value>,
    /// What its manifest says its settings are (`configSchema`, a JSON
    /// Schema), which a change of them is checked against.
    pub config_schema: Option<Map<String, Value>>,
    /// The options its `configSchema` lowers to, their values and what
    /// the settings set that could not be used; `None` without a schema.
    pub options: Option<AgentPluginOptionsStatus>,
}

impl AgentPackageGuest {
    /// What it asks for and was not granted, which a user's consent grants:
    /// none for a WASM guest, which needs no grant.
    pub fn ungranted(&self) -> Option<&PackagePermissions> {
        let granted = self.granted_permissions.as_ref() == Some(&self.permissions);
        (self.runtime == RuntimeKind::Process && !granted).then_some(&self.permissions)
    }
}

/// A plugin's options: what it takes, what each is now and where that was
/// set, and what its settings set that could not be used.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentPluginOptionsStatus {
    pub schema: PluginOptionSchema,
    /// One per option of the schema, in its order.
    pub values: Vec<ResolvedPluginOption>,
    pub issues: Vec<String>,
}

impl AgentPluginOptionsStatus {
    pub fn hide_secrets(&mut self) {
        for spec in self.schema.options.iter_mut().filter(|s| s.is_secret()) {
            spec.default = None;
            if let Some(option) = self.values.iter_mut().find(|v| v.key == spec.key) {
                option.value = None;
            }
        }
    }

    pub fn new(schema: PluginOptionSchema, resolved: ResolvedPluginOptions) -> Self {
        Self {
            schema,
            values: resolved.values,
            issues: resolved.issues,
        }
    }
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentPluginOverview {
    pub packages: Vec<AgentPackageStatus>,
    pub marketplaces: Vec<AgentMarketplace>,
    pub builtins: Vec<AgentPluginStatus>,
    pub safe_mode: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentPluginStatus {
    pub name: String,
    /// What it gives the model or the user (its descriptor's).
    pub summary: String,
    pub group: AgentPluginGroup,
    pub state: AgentPluginState,
    pub error: Option<String>,
    /// Set while the plugin is active but the kernel left part of it out of
    /// turns (degraded): a context or turn admission contributor that
    /// failed, with what it said. Cleared when it works again.
    pub warning: Option<String>,
    /// Whether the settings let it run; a core plugin always is.
    pub enabled: bool,
    /// Set when the plugin cannot be disabled.
    pub lock: Option<AgentPluginLock>,
    /// A pending automatic restart after its fault, or the ones the window
    /// counts.
    pub restart: Option<ModuleRestart>,
    pub contributions: AgentPluginContributions,
    /// Its options, for a plugin that takes some.
    pub options: Option<AgentPluginOptionsStatus>,
}

/// Where a plugin sits in the Agent's composition.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AgentPluginGroup {
    /// Tools and tool sources the model can call, with their rules.
    Capability,
    /// Sections of the world state the model reads at turn admission.
    Context,
    /// The host services and the kernel; never disabled.
    Core,
}

impl ModuleGroup for AgentPluginGroup {
    fn is_core(self) -> bool {
        self == Self::Core
    }
}

/// What a plugin has registered in the kernel registries now, in
/// registration order. Empty while it is not running.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[serde(default)]
pub struct AgentPluginContributions {
    pub context_renderers: Vec<String>,
    pub continuation_hooks: Vec<String>,
    pub tool_lifecycle_hooks: Vec<String>,
    pub tool_presenters: Vec<String>,
    pub actions: Vec<String>,

    /// Registered tool names (`ToolRegistry`).
    pub tools: Vec<String>,
    /// Tool source ids (`ToolSourceRegistry`); their tools vary per step.
    pub tool_sources: Vec<String>,
    pub web_sources: Vec<String>,
    pub context: Vec<AgentPluginContextContribution>,
    pub turn_admission: Vec<String>,
    pub prompt: Vec<String>,
    pub approval_rules: Vec<String>,
    pub observers: Vec<String>,
}

/// One context contributor and the section kinds it declares.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentPluginContextContribution {
    pub id: String,
    pub kinds: Vec<String>,
}

impl AgentPackageStatus {
    pub fn hide_secret_settings(&mut self) {
        if let Some(guest) = &mut self.guest {
            if let Some(properties) = guest
                .config_schema
                .as_mut()
                .and_then(|schema| schema.get_mut("properties"))
                .and_then(Value::as_object_mut)
            {
                for (key, property) in properties {
                    if property.get("x-secret") == Some(&Value::Bool(true)) {
                        guest.settings.remove(key);
                        *property = serde_json::json!({"x-secret": true});
                    }
                }
            }
            if let Some(opts) = &mut guest.options {
                opts.hide_secrets();
            }
        }
    }
}
