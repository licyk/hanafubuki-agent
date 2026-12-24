//! Writing settings by key: [`AgentConfig::write_values`] writes the
//! settings of `config.toml` that have a spec, and `config set`
//! ([`AgentConfig::set_user_value`]) writes through it;
//! [`AgentConfig::write_entry_values`] writes the keys of one entry of a
//! table the settings do not read (a profile, a role, a plugin's MCP
//! server), which its caller checks.

use std::collections::BTreeMap;

use hanafubuki_agent_foundation::settings::{SettingApply, SettingSpec};
use hanafubuki_agent_packages::{PluginId, PluginOptionSchema};
use serde_json::{Map, Value};

use super::AgentConfig;
use crate::keys::{self, KeyChange, KeyTarget, AGENTS, PLUGIN_OPTIONS, PROFILES};
use crate::layers::SettingSource;
use crate::overrides::parse_value;
use crate::sections::{setting_spec, specs};
use crate::{is_role_name, AgentSettings, PluginOptionKey};

pub use hanafubuki_agent_settings_types::{
    SettingChange, SettingWriteOp, SettingsWrite, SettingsWriteOutcome,
};

/// An entry of a table of the user's `config.toml` that a settings page
/// edits key by key, its keys checked by the caller.
#[derive(Clone, Copy, Debug)]
pub enum UserEntry<'a> {
    /// `[profiles.<name>]`.
    Profile(&'a str),
    /// `[agents.<name>]`, a role.
    Role(&'a str),
    /// `[plugins."<plugin>".mcpServers.<server>]`, how the user restricts a
    /// plugin's MCP server.
    PluginMcpServer {
        plugin: &'a PluginId,
        server: &'a str,
    },
    /// `[pluginOptions.remote.servers.<name>]`, one named remote server.
    RemoteServer(&'a str),
}

impl UserEntry<'_> {
    fn path(self) -> Result<Vec<String>, String> {
        let named = |table: &str, name: &str| {
            if name.trim().is_empty() {
                Err(format!("an entry of `{table}` has a name"))
            } else {
                Ok(vec![table.to_string(), name.to_string()])
            }
        };
        match self {
            Self::Profile(name) => named(PROFILES, name),
            Self::Role(name) if is_role_name(name) => named(AGENTS, name),
            Self::Role(name) => Err(format!("`{name}` cannot be a role's name")),
            Self::PluginMcpServer { plugin, server } => {
                let mut path = named("plugins", &plugin.key())?;
                path.extend(named("mcpServers", server)?);
                Ok(path)
            }
            Self::RemoteServer(name) => {
                let mut path = named(PLUGIN_OPTIONS, "remote")?;
                path.extend(named("servers", name)?);
                Ok(path)
            }
        }
    }
}

impl AgentConfig {
    /// Writes `values` into `entry` of the user's `config.toml`, each key
    /// dotted relative to it (`tools.allow`) and `null` removing it, keeping
    /// the rest of the file as written. The caller checks the values.
    pub fn write_entry_values(
        &self,
        entry: UserEntry<'_>,
        values: &Map<String, Value>,
    ) -> Result<(), String> {
        let prefix = entry.path()?;
        let mut change = Map::new();
        for (key, value) in values {
            let mut path = prefix.clone();
            path.extend(key.split('.').map(str::to_string));
            keys::insert(&mut change, &path, value.clone());
        }
        self.write_user_change(&change)
    }

    /// Removes `entry` from the user's `config.toml`.
    pub fn remove_entry(&self, entry: UserEntry<'_>) -> Result<(), String> {
        let mut change = Map::new();
        keys::insert(&mut change, &entry.path()?, Value::Null);
        self.write_user_change(&change)
    }

    fn write_user_change(&self, change: &Map<String, Value>) -> Result<(), String> {
        let mut cached = self.inner.settings.lock();
        self.load_user_settings()?;
        self.inner.settings_file.write(change)?;
        *cached = None;
        let resolved = self.load_resolved()?;
        *cached = Some(resolved);
        Ok(())
    }

    /// Writes `write` into the user's `config.toml`, keeping comments and
    /// the keys it does not name as written. Each value is checked against
    /// its setting's spec first, then the changed file is read again, and
    /// the write is refused when that finds a value it cannot use (a rule
    /// across settings, a URL that does not parse): the changes of one
    /// write, a commit group's among them, are checked together. A refused
    /// write changes nothing.
    pub fn write_values(&self, write: &SettingsWrite) -> Result<SettingsWriteOutcome, String> {
        self.write_values_with_options(write, &BTreeMap::new())
    }

    /// [`Self::write_values`], where a key may also be a plugin option
    /// (`pluginOptions.<plugin>.<option>`) of a plugin `options` holds the
    /// schema of, by name, checked against its spec there.
    pub fn write_values_with_options(
        &self,
        write: &SettingsWrite,
        options: &BTreeMap<String, PluginOptionSchema>,
    ) -> Result<SettingsWriteOutcome, String> {
        let (changes, applies): (Vec<_>, Vec<_>) = write
            .changes
            .iter()
            .map(|change| checked_change(change, options))
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .unzip();
        let mut cached = self.inner.settings.lock();
        let user = self.load_user_settings()?;
        keys::check_changes(
            &user.document,
            &changes,
            &AgentSettings::default(),
            &Default::default(),
        )?;
        let document = keys::layer_patch(&user.document, &changes);
        self.inner.settings_file.write(&document)?;
        *cached = None;
        let resolved = self.load_resolved()?;
        *cached = Some(resolved.clone());
        Ok(outcome(&changes, &applies, &resolved.sources))
    }

    /// The layer each setting's value comes from, by key; a setting no
    /// layer sets is not listed, and is [`SettingSource::Default`].
    pub fn setting_sources(&self) -> Result<BTreeMap<String, SettingSource>, String> {
        self.resolved().map(|resolved| resolved.sources)
    }

    /// Writes a profile's settings and registered plugin options atomically.
    /// Keys are relative to the profile; reset removes an override.
    pub fn write_profile_values(
        &self,
        name: &str,
        write: &SettingsWrite,
        options: &BTreeMap<String, PluginOptionSchema>,
    ) -> Result<(), String> {
        let prefix = UserEntry::Profile(name).path()?;
        let changes = write
            .changes
            .iter()
            .map(|change| checked_change(change, options).map(|(change, _)| change))
            .collect::<Result<Vec<_>, _>>()?;
        let mut cached = self.inner.settings.lock();
        let user = self.load_user_settings()?;
        let profile = keys::lookup(&user.document, &prefix)
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let standalone = crate::standalone::decode_standalone(
            &user.document,
            &Default::default(),
            &mut Default::default(),
        );
        keys::check_changes(&profile, &changes, &user.value, &standalone)?;
        let mut document = Map::new();
        keys::insert(
            &mut document,
            &prefix,
            Value::Object(keys::layer_patch(&profile, &changes)),
        );
        self.inner.settings_file.write(&document)?;
        *cached = None;
        Ok(())
    }

    /// Sets `key` (a dotted TOML key, as [`Self::value`] reads) in the
    /// user's `config.toml` to `raw`, TOML or, when it is not, a string as
    /// for `-c`. The key must be a setting (written by
    /// [`Self::write_values`] when it has a spec), a profile's setting or a
    /// project's `trustLevel`, and the value one the Agent can use; the rest
    /// of the file stays as written.
    pub fn set_user_value(&self, key: &str, raw: &str) -> Result<(), String> {
        let value = serde_json::to_value(parse_value(raw))
            .map_err(|error| format!("`{key}` cannot take this value: {error}"))?;
        self.set_user_json(key, value)
    }

    /// [`Self::set_user_value`] with the value already read.
    pub fn set_user_json(&self, key: &str, value: Value) -> Result<(), String> {
        let path = keys::parse_key(key)?;
        keys::refuse_plugin_option(key, &path)?;
        let target = keys::target(key, &path)?;
        let (relative, profile) = match &target {
            KeyTarget::Setting(setting) => (*setting, None),
            KeyTarget::Profile { name, key } => (*key, Some(*name)),
            KeyTarget::ProjectTrust => (&[][..], None),
        };
        let name = relative.join(".");
        if name == "network.proxy" || (profile.is_some() && keys::is_proxy_key(&name)) {
            let changes = if name == "network.proxy" {
                let text = value.as_str().ok_or("network.proxy requires text")?;
                crate::AgentProxy::try_from(text.to_owned())
                    .map_err(|e| format!("`network.proxy` cannot take this value: {e}"))?;
                crate::network::legacy_fields(&value)
                    .into_iter()
                    .map(|(key, v)| SettingChange {
                        key: format!("network.{key}"),
                        op: SettingWriteOp::Set(v),
                    })
                    .collect()
            } else {
                vec![SettingChange {
                    key: name,
                    op: SettingWriteOp::Set(value),
                }]
            };
            let write = SettingsWrite { changes };
            return match profile {
                Some(name) => self.write_profile_values(name, &write, &BTreeMap::new()),
                None => self.write_values(&write).map(drop),
            };
        }
        if let KeyTarget::Setting(setting) = target {
            if let Some(spec) = spec_at(setting) {
                let change = SettingChange {
                    key: spec.key.clone(),
                    op: SettingWriteOp::Set(value),
                };
                return self
                    .write_values(&SettingsWrite {
                        changes: vec![change],
                    })
                    .map(drop);
            }
        }
        let mut cached = self.inner.settings.lock();
        let user = self.load_user_settings()?;
        match target {
            KeyTarget::Setting(setting) => keys::check_setting(
                key,
                setting,
                &user.document,
                &value,
                &AgentSettings::default(),
            )?,
            KeyTarget::Profile { name, key: setting } => {
                let profile = keys::lookup(&user.document, &path[..2])
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                let checked = match spec_at(setting) {
                    Some(spec) => spec
                        .check(&value)
                        .map(drop)
                        .map_err(|error| refused(&spec.key, error)),
                    None => Ok(()),
                };
                checked
                    .and_then(|()| keys::check_setting(key, setting, &profile, &value, &user.value))
                    .map_err(|error| format!("{error} (profile `{name}`)"))?
            }
            KeyTarget::ProjectTrust => keys::check_trust(key, &value)?,
        }
        // Only the key is written: the write keeps every other key as the
        // file has it.
        let mut change = Map::new();
        keys::insert(&mut change, &path, value);
        self.inner.settings_file.write(&change)?;
        *cached = None;
        Ok(())
    }
}

/// The change as a key path and the value it writes (`None` removes it),
/// once the spec takes it, and when it applies.
fn checked_change(
    change: &SettingChange,
    options: &BTreeMap<String, PluginOptionSchema>,
) -> Result<(KeyChange, SettingApply), String> {
    let spec = match PluginOptionKey::parse(&change.key)? {
        Some(option) => options
            .get(&option.row)
            .and_then(|schema| schema.option(&option.key))
            .ok_or_else(|| format!("the plugin {} has no option `{}`", option.row, option.key))?,
        None => setting_spec(&change.key)
            .ok_or_else(|| format!("`{}` is not a setting of config.toml", change.key))?,
    };
    let value = match &change.op {
        SettingWriteOp::Set(raw) => Some(
            spec.check(raw)
                .map_err(|error| refused(&change.key, error))?
                .to_json(),
        ),
        SettingWriteOp::Reset => None,
    };
    let change = KeyChange {
        key: change.key.clone(),
        path: keys::parse_key(&change.key)?,
        // A TOML file has no null: a nullable text set to null is removed.
        value: value.filter(|value| !value.is_null()),
    };
    Ok((change, spec.apply))
}

/// The spec whose key is the key path `path`.
fn spec_at(path: &[String]) -> Option<&'static SettingSpec> {
    specs()
        .iter()
        .find(|spec| spec.key.split('.').eq(path.iter().map(String::as_str)))
}

/// A spec's refusal ("`key` is between 1 and 16") as a write's; a plugin
/// option's spec names its key in its table.
fn refused(key: &str, error: String) -> String {
    let relative = key.rsplit('.').next().unwrap_or(key);
    match [key, relative]
        .iter()
        .find_map(|name| error.strip_prefix(&format!("`{name}` ")))
    {
        Some(reason) => format!("`{key}` cannot take this value: it {reason}"),
        None => error,
    }
}

fn outcome(
    changes: &[KeyChange],
    applies: &[SettingApply],
    sources: &BTreeMap<String, SettingSource>,
) -> SettingsWriteOutcome {
    let written = changes
        .iter()
        .map(|change| change.key.clone())
        .collect::<Vec<_>>();
    let shadowed = written
        .iter()
        .filter_map(|key| match sources.get(key)? {
            SettingSource::Default | SettingSource::User => None,
            source => Some((key.clone(), source.clone())),
        })
        .collect();
    let apply = written
        .iter()
        .cloned()
        .zip(applies.iter().copied())
        .collect();
    SettingsWriteOutcome {
        written,
        shadowed,
        apply,
    }
}
