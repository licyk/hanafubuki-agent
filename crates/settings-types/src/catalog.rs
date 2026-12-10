use hanafubuki_agent_foundation::settings::{SettingApply, SettingSpec, SettingValue};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::PathBuf;

/// The layer a setting's value comes from: the highest whose document sets
/// it to a value the settings use.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    tag = "type"
)]
pub enum SettingSource {
    /// No layer sets it.
    Default,
    /// The user's `config.toml`.
    User,
    /// The profile `-p` selects.
    Profile { name: String },
    /// A trusted project's file.
    Project { path: PathBuf },
    /// A `-c` override.
    Override,
}

/// One heading of settings, in the order a settings page lists them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsSection {
    pub id: String,
    pub title: String,
    /// The tab it is shown under.
    pub group: SettingsGroup,
    /// Its place among the sections of its group, lowest first.
    pub order: u16,
    pub settings: Vec<SettingSpec>,
    /// Each setting's value as the configuration resolves it, in the order
    /// of `settings`; empty when only the schema is requested.
    pub values: Vec<SettingState>,
}

/// The tabs of a settings page, in their order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SettingsGroup {
    General,
    Model,
    Tools,
    Memory,
    Context,
    Network,
    Interface,
    /// Managing the plugins themselves — what is installed, where it came
    /// from, what a new one starts as — apart from the settings those plugins
    /// read, which are a tab per row.
    PluginManagement,
    Plugins,
    Advanced,
}

/// One setting's value as the configuration resolves it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingState {
    /// Set on client projections when a stored secret can be requested separately.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub secret_set: bool,
    pub key: String,
    /// `None` when nothing sets it and it has no default.
    pub value: Option<SettingValue>,
    /// The layer the value comes from.
    pub source: SettingSource,
    /// Why a layer's value of it could not be used, when one could not.
    pub issue: Option<String>,
}

impl SettingsSection {
    pub fn new(
        id: &str,
        title: &str,
        group: SettingsGroup,
        order: u16,
        settings: Vec<SettingSpec>,
    ) -> Self {
        Self {
            id: id.to_string(),
            title: title.to_string(),
            group,
            order,
            settings,
            values: Vec::new(),
        }
    }
}

/// `spec` with its one-line summary.
/// A change of settings by key, as a settings page or `config set` makes
/// it: every value is checked, and the change is written as a whole or not
/// at all. A host's frontend sends it, so it is strict.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SettingsWrite {
    pub changes: Vec<SettingChange>,
}

/// One setting's change.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SettingChange {
    /// The setting's key, dotted (`memory.maxSourceAgeDays`).
    pub key: String,
    pub op: SettingWriteOp,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SettingWriteOp {
    /// Sets the key in the user's file to this value, which its spec must
    /// take as a write: in its bounds, a current name of a choice that is
    /// not disabled. `null` resets a nullable text.
    Set(Value),
    /// Removes the key from the user's file, so the layer below it applies
    /// again, or the default.
    Reset,
}

/// What a write did.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsWriteOutcome {
    /// The keys written, in the order of the changes.
    pub written: Vec<String>,
    /// The written keys a layer above the user's file sets, with that
    /// layer: the value written does not apply while it does.
    pub shadowed: Vec<(String, SettingSource)>,
    /// When each written key's change takes effect.
    pub apply: Vec<(String, SettingApply)>,
}
