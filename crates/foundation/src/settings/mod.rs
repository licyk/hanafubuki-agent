//! The settings vocabulary: what one user-configurable value is, the values
//! it takes and how a change of it applies. A plugin's options are a list
//! of these, and so is every section of the configuration that declares
//! its keys.
//!
//! A value is read tolerantly ([`SettingSpec::read`]): a renamed choice is
//! read as its current value, and a number out of range comes back with
//! its clamped value for the caller to use or refuse. A write is strict
//! ([`SettingSpec::check`]): it takes neither, nor a disabled choice.
//! Both are this vocabulary's only rules; a rule across settings is its
//! owner's.

mod read;

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub use read::SettingProblem;

/// One setting.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingSpec {
    /// Its key, camelCase, relative to where its owner keeps it: dotted
    /// from the file's root for the configuration (`memory.maxSourceAgeDays`),
    /// the key in its table for a plugin's option.
    pub key: String,
    /// What a row is labelled.
    pub label: String,
    /// One line, the row's description.
    pub summary: String,
    /// More, shown below the row when it is selected.
    pub help: Option<String>,
    pub kind: SettingKind,
    /// Edit text with its line breaks intact.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub multiline: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub picker: Option<SettingPicker>,
    /// The text editor accepts provider-specific effort IDs, parsed by the shared model policy.
    #[serde(skip)]
    pub reasoning_effort: bool,
    /// What it is when nothing usable sets it; `None` when it has none.
    pub default: Option<SettingValue>,
    pub apply: SettingApply,
    /// Shown only when advanced settings are.
    pub advanced: bool,
    /// Shown only while another setting of its owner has a value.
    pub visible_if: Option<SettingCondition>,
    /// The settings of one group are written together, so that a rule
    /// across them is checked once (a search provider and its URL).
    pub commit_group: Option<String>,
    /// Further words a search matches it by.
    pub keywords: Vec<String>,
}

impl SettingSpec {
    /// A field follows its parent's visibility as well as its value. A
    /// cyclic dependency in a supplied catalog cannot expose a field.
    pub fn visible_in(
        &self,
        fields: &[Self],
        mut matches: impl FnMut(&SettingCondition) -> bool,
    ) -> bool {
        let mut condition = self.visible_if.as_ref();
        for _ in 0..=fields.len() {
            let Some(gate) = condition else { return true };
            if !matches(gate) {
                return false;
            }
            condition = fields
                .iter()
                .find(|spec| spec.key == gate.key)
                .and_then(|spec| spec.visible_if.as_ref());
        }
        false
    }

    pub fn is_secret(&self) -> bool {
        matches!(self.kind, SettingKind::Text { secret: true, .. })
    }

    pub fn with_picker(mut self, picker: SettingPicker) -> Self {
        self.picker = Some(picker);
        self
    }

    /// A setting with no summary, help or default, applied live; the rest
    /// is set with struct update syntax.
    pub fn new(key: impl Into<String>, label: impl Into<String>, kind: SettingKind) -> Self {
        Self {
            key: key.into(),
            label: label.into(),
            summary: String::new(),
            help: None,
            kind,
            multiline: false,
            picker: None,
            reasoning_effort: false,
            default: None,
            apply: SettingApply::Live,
            advanced: false,
            visible_if: None,
            commit_group: None,
            keywords: Vec::new(),
        }
    }
}

/// Catalog-backed editors for provider, model and tool settings. Keys are
/// relative to the owning section or record.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    tag = "type"
)]
pub enum SettingPicker {
    Provider,
    Model {
        provider_key: String,
    },
    AgentTools,
    NamedTools {
        names: Vec<String>,
    },
    /// The Agent's plugin rows, as the `plugins` collection lists them; a
    /// row that cannot be turned off is not offered.
    Plugins,
    McpTools,
    McpToolPolicy {
        policy_key: String,
    },
    McpToolConcurrency,
    HookToolMatcher,
    Role,
}

/// What values a setting takes. Bounds are inclusive; `None` is unbounded.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    tag = "type"
)]
pub enum SettingKind {
    Boolean,
    Integer {
        minimum: Option<i64>,
        maximum: Option<i64>,
    },
    Number {
        minimum: Option<f64>,
        maximum: Option<f64>,
    },
    Text {
        maximum_chars: Option<u32>,
        /// Drawn as dots, and never returned by a catalog.
        secret: bool,
        /// `null` is a value: the setting is unset.
        nullable: bool,
    },
    Path {
        must_be_absolute: bool,
    },
    Choice {
        values: Vec<SettingChoice>,
    },
    /// Its choices, a text typed in their place, and (`nullable`) unset.
    /// It is read as a text: the values are what is offered, not all it
    /// takes, and the setting's owner checks a typed one when it writes.
    ChoiceOrText {
        values: Vec<SettingChoice>,
        maximum_chars: Option<u32>,
        nullable: bool,
    },
    TextList {
        maximum_items: Option<u32>,
        maximum_item_chars: Option<u32>,
    },
    /// A list of `<item>:<color>` entries, its items offered from `items`
    /// and its colours from `colors`; an editor offers both. It is read as
    /// a text list: the entries are what is kept, and the setting's owner
    /// decides what an entry it cannot use means.
    Palette {
        maximum_items: Option<u32>,
        maximum_item_chars: Option<u32>,
        /// The item ids an entry may name, as they are offered.
        items: Vec<SettingChoice>,
        /// The colours an entry may name, as they are offered.
        colors: Vec<SettingChoice>,
    },
}

/// One value of a choice.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingChoice {
    pub value: String,
    pub label: String,
    /// Former names of the value, read as it and never written.
    pub aliases: Vec<String>,
    /// Why it cannot be chosen now; a value already set stays readable.
    pub disabled: Option<String>,
}

impl SettingChoice {
    pub fn new(value: impl Into<String>, label: impl Into<String>) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
            aliases: Vec::new(),
            disabled: None,
        }
    }
}

/// One setting's value, as its kind reads it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum SettingValue {
    Boolean(bool),
    Integer(i64),
    Number(f64),
    /// A text, a path or a choice.
    Text(String),
    TextList(Vec<String>),
    /// A nullable text that is unset.
    Null,
}

impl SettingValue {
    pub fn to_json(&self) -> Value {
        match self {
            Self::Boolean(value) => Value::Bool(*value),
            Self::Integer(value) => Value::from(*value),
            Self::Number(value) => Value::from(*value),
            Self::Text(value) => Value::String(value.clone()),
            Self::TextList(values) => Value::from(values.clone()),
            Self::Null => Value::Null,
        }
    }
}

/// When a change takes effect.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SettingApply {
    /// In the running Agent, its sessions included.
    Live,
    /// From the next session on.
    NextSession,
    /// When the Agent next starts.
    NextLaunch,
}

/// A setting shown only while the setting `key` of the same owner is
/// `equals`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingCondition {
    pub key: String,
    pub equals: SettingValue,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub one_of: Vec<SettingValue>,
}

impl SettingCondition {
    pub fn matches(&self, value: &SettingValue) -> bool {
        value == &self.equals || self.one_of.contains(value)
    }
}
