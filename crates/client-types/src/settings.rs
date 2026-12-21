use hanafubuki_agent_foundation::settings::SettingSpec;
use hanafubuki_agent_foundation::settings::SettingValue;
use hanafubuki_agent_settings_types::SettingsGroup;
use hanafubuki_agent_settings_types::SettingsSection;
use serde::Deserialize;
use serde::Serialize;
use serde_json::Map;
use serde_json::Value;
use std::collections::BTreeMap;

/// What can be done to a collection or to one of its records. `add`,
/// `save` and `delete` take the values and remove the record; the others
/// are the owner's (`set_default`, `list_models`, `connect`, `trust`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsAction {
    pub id: String,
    pub label: String,
    pub scope: SettingsActionScope,
    /// Asks before it runs.
    pub confirm: bool,
    /// For an `add` whose new record the user names (an MCP server, a
    /// profile, a project), what the name is asked by; `None` when the
    /// owner names it.
    pub names_record: Option<String>,
}

impl SettingsAction {
    pub fn record(id: &str, label: &str) -> Self {
        Self {
            id: id.to_string(),
            label: label.to_string(),
            scope: SettingsActionScope::Record,
            confirm: false,
            names_record: None,
        }
    }

    pub fn collection(id: &str, label: &str) -> Self {
        Self {
            scope: SettingsActionScope::Collection,
            ..Self::record(id, label)
        }
    }

    pub fn confirmed(self) -> Self {
        Self {
            confirm: true,
            ..self
        }
    }

    /// An `add` whose new record is named `label` by the user.
    pub fn named(self, label: &str) -> Self {
        Self {
            names_record: Some(label.to_string()),
            ..self
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SettingsActionScope {
    Collection,
    Record,
}

/// What an action did.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsActionOutcome {
    /// The record it made, for `add`.
    pub record: Option<String>,
    /// What it found, for an action that reads (`list_models`).
    pub message: Option<String>,
    /// Returned once to the trusted editor that requested issuance. Never
    /// render it in an ordinary action notification.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issued_credential: Option<String>,
}

impl std::fmt::Debug for SettingsActionOutcome {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SettingsActionOutcome")
            .field("record", &self.record)
            .field("message", &self.message)
            .field("credential_issued", &self.issued_credential.is_some())
            .finish()
    }
}

/// An action to run on a collection, or on one of its records. A host's
/// frontend sends it, so it is strict.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SettingsActionRequest {
    pub collection: String,
    /// The record it runs on; for `add` in a collection whose records the
    /// user names (an MCP server, a profile), the new record's id.
    #[serde(default)]
    pub record: Option<String>,
    pub action: String,
    /// The collection's revision as it was read, for a collection that has
    /// one: a write over a revision that moved is refused.
    #[serde(default)]
    pub expected_revision: Option<u64>,
    /// The fields `add` and `save` write, keys relative to the record, each
    /// checked against its spec; a field left out keeps its value (a secret
    /// included), and `null` unsets an optional one.
    #[serde(default)]
    pub values: Map<String, Value>,
}

impl SettingsActionRequest {
    /// The record it names, which the action needs.
    pub fn record_id(&self) -> Result<&str, String> {
        self.record
            .as_deref()
            .ok_or_else(|| format!("`{}` runs on a record: name it", self.action))
    }

    /// The revision it was read at, which a write of its collection needs.
    pub fn revision(&self) -> Result<u64, String> {
        self.expected_revision.ok_or_else(|| {
            format!(
                "a write of `{}` names the revision it was read at",
                self.collection
            )
        })
    }

    pub fn unknown_action<T>(&self) -> Result<T, String> {
        Err(format!(
            "the settings collection `{}` has no action `{}`",
            self.collection, self.action
        ))
    }
}

impl std::fmt::Debug for SettingsActionRequest {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SettingsActionRequest")
            .field("collection", &self.collection)
            .field("record", &self.record)
            .field("action", &self.action)
            .field("expected_revision", &self.expected_revision)
            .field("values", &self.values.keys().collect::<Vec<_>>())
            .finish()
    }
}

/// Every setting, as a settings page shows it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsCatalog {
    pub tool_choices: SettingsToolChoices,
    pub sections: Vec<SettingsSection>,
    pub collections: Vec<SettingsCollection>,
}

impl SettingsCatalog {
    pub fn for_client(mut self) -> Self {
        for section in &mut self.sections {
            for field in section.settings.iter_mut().filter(|s| s.is_secret()) {
                field.default = None;
                if let Some(state) = section.values.iter_mut().find(|s| s.key == field.key) {
                    state.secret_set = state
                        .value
                        .take()
                        .is_some_and(|v| !matches!(v, SettingValue::Null));
                }
            }
        }
        for group in &mut self.collections {
            for field in group.record.iter_mut().filter(|s| s.is_secret()) {
                field.default = None;
                for record in &mut group.records {
                    record.values.remove(&field.key);
                }
            }
        }
        self
    }

    pub fn secret_field(
        &self,
        group: &str,
        record: Option<&str>,
        key: &str,
    ) -> Result<Option<String>, String> {
        let value = if let Some(id) = record {
            let collection = self
                .collections
                .iter()
                .find(|c| c.id == group && c.record.iter().any(|s| s.key == key && s.is_secret()))
                .ok_or("unknown secret field")?;
            collection
                .records
                .iter()
                .find(|r| r.id == id)
                .ok_or("unknown settings record")?
                .values
                .get(key)
        } else {
            let section = self
                .sections
                .iter()
                .find(|section| {
                    section.id == group
                        && section
                            .settings
                            .iter()
                            .any(|s| s.key == key && s.is_secret())
                })
                .ok_or("unknown secret field")?;
            section
                .values
                .iter()
                .find(|v| v.key == key)
                .and_then(|v| v.value.as_ref())
        };
        match value {
            Some(SettingValue::Text(text)) => Ok(Some(text.clone())),
            None | Some(SettingValue::Null) => Ok(None),
            _ => Err("the field does not contain secret text".into()),
        }
    }
}

/// Suggestions for editable tool fields. MCP filters use original server
/// names. `plugins` and `providers` are the patterns a tool pattern takes
/// beside a name (`plugin:web`, `provider:mcp.github`), so a field that
/// takes patterns can offer them; a field that takes names alone ignores
/// them.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsToolChoices {
    pub agent: Vec<String>,
    #[serde(default)]
    pub plugins: Vec<String>,
    #[serde(default)]
    pub providers: Vec<String>,
    pub mcp: BTreeMap<String, Vec<String>>,
}

/// A list of records edited one at a time (the Providers, the MCP
/// servers), each record's fields described by `record`, their defaults
/// what an `add` writes when a field is left out.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsCollection {
    pub id: String,
    pub title: String,
    pub group: SettingsGroup,
    /// The fields of one record, keys relative to it. A collection without
    /// a `save` action shows them and writes none.
    pub record: Vec<SettingSpec>,
    pub records: Vec<SettingsRecord>,
    pub actions: Vec<SettingsAction>,
    /// The revision of the file the records are in, for a collection whose
    /// writes name it ([`SettingsActionRequest::expected_revision`]).
    pub revision: Option<u64>,
    /// Why its records could not all be read.
    pub issues: Vec<String>,
}

impl SettingsCollection {
    pub fn new(id: &str, title: &str, group: SettingsGroup, record: Vec<SettingSpec>) -> Self {
        Self {
            id: id.to_string(),
            title: title.to_string(),
            group,
            record,
            records: Vec::new(),
            actions: Vec::new(),
            revision: None,
            issues: Vec::new(),
        }
    }

    pub fn with_actions(mut self, actions: Vec<SettingsAction>) -> Self {
        self.actions = actions;
        self
    }

    /// The collection whose owner could not be read: no records, and why.
    pub fn unavailable(mut self, error: impl ToString) -> Self {
        self.issues.push(error.to_string());
        self
    }
}

/// One record of a collection.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsRecord {
    pub id: String,
    pub label: String,
    /// One line about it.
    pub summary: String,
    /// A short state shown beside it (`default`, `off`, `ready`).
    pub state: Option<String>,
    /// What is wrong with it now, when something is.
    pub issue: Option<String>,
    /// Why its fields are shown and not written here (a role defined in a
    /// file), when they are not; its actions still run.
    pub read_only: Option<String>,
    /// Its fields' values by key, including secrets for the local settings UI.
    pub values: BTreeMap<String, SettingValue>,
    /// The keys of its secret fields that hold a value.
    pub secrets_set: Vec<String>,
}
