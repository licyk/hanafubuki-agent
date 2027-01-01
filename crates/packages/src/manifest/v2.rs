//! v2 runtime (`node`, `bun`, `python`, `binary`, `command`) and declarative
//! `settings` array lowering for `.hanafubuki-plugin/plugin.json`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::code::{PackageRuntime, RuntimeKind};
use super::fields::{kind, Fields};

/// Whether a v2 HTTP/WS extension process runs unconfined (Trust-on-Install)
/// or inside the platform's restricted plugin sandbox (opt-in).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SandboxMode {
    #[default]
    None,
    Restricted,
}

/// `runtime.type` in `node | bun | python | binary | command`: a local HTTP/WS
/// extension process supervised by the Agent over Host Bridge.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HttpRuntime {
    pub kind: RuntimeKind,
    /// Relative script or executable path (`./dist/index.mjs`, `./main.py`).
    pub entry: Option<String>,
    /// Explicit command vector (required for `command`, optional fallback for others).
    pub command: Vec<String>,
    /// Per-platform executable paths (`"windows-x86_64": "./bin/ext.exe"`).
    pub platforms: BTreeMap<String, String>,
    /// Python `requirements.txt` path inside the package (`./requirements.txt`).
    pub requirements: Option<String>,
    /// Optional Python interpreter override for local development (`./.venv/bin/python` or absolute).
    pub python: Option<String>,
    /// Optional working directory (`./...`), defaulting to the package root.
    pub cwd: Option<String>,
    /// Static environment variables merged into the process environment.
    pub env: BTreeMap<String, String>,
    /// Opt-in OS sandbox mode; defaults to `SandboxMode::None` (Trust-on-Install).
    pub sandbox: SandboxMode,
}

pub(super) fn parse_http_runtime(
    runtime_kind: RuntimeKind,
    mut fields: Fields<'_>,
) -> Option<PackageRuntime> {
    let entry = fields.string("entry").filter(|s| !s.trim().is_empty());
    let command = fields.strings("command");
    let platforms = string_map(&mut fields, "platforms");
    let requirements = fields
        .string("requirements")
        .filter(|s| !s.trim().is_empty());
    let python = fields.string("python").filter(|s| !s.trim().is_empty());
    let cwd = fields.string("cwd").filter(|s| !s.trim().is_empty());
    let env = string_map(&mut fields, "env");
    let sandbox = match fields.string("sandbox").as_deref() {
        None | Some("none") => SandboxMode::None,
        Some("restricted") => SandboxMode::Restricted,
        Some(_) => {
            fields.issue(
                "sandbox",
                "expected \"none\" or \"restricted\"; \"none\" is used",
            );
            SandboxMode::None
        }
    };
    let valid = match runtime_kind {
        RuntimeKind::Node | RuntimeKind::Bun | RuntimeKind::Python => {
            entry.is_some() || !command.is_empty()
        }
        RuntimeKind::Binary => entry.is_some() || !platforms.is_empty() || !command.is_empty(),
        RuntimeKind::Command => !command.is_empty(),
        RuntimeKind::Process | RuntimeKind::Wasm => false,
    };
    if !valid {
        let requirement = match runtime_kind {
            RuntimeKind::Command => "a command runtime needs `command`",
            RuntimeKind::Binary => "a binary runtime needs `platforms`, `entry`, or `command`",
            _ => "this runtime needs `entry` or `command`",
        };
        fields.issue("entry", &format!("{requirement}; the runtime is ignored"));
        return None;
    }
    Some(PackageRuntime::Http(HttpRuntime {
        kind: runtime_kind,
        entry,
        command,
        platforms,
        requirements,
        python,
        cwd,
        env,
        sandbox,
    }))
}

/// Converts a v2 `settings` array (`[{ id, label, type, ... }]`) into a JSON
/// Schema object so the existing settings catalog, TUI forms and validation
/// handle v2 settings uniformly.
pub(super) fn settings_array_to_schema(
    items: &[Value],
    issues: &mut Vec<String>,
) -> Option<Map<String, Value>> {
    let mut properties = Map::new();
    for (index, item) in items.iter().enumerate() {
        let label = format!("settings[{index}]");
        let Some(object) = item.as_object() else {
            issues.push(format!(
                "ignoring {label}: expected an object, found {}",
                kind(item)
            ));
            continue;
        };
        let mut fields = Fields::new(object, &format!("{label}."), issues);
        let Some(id) = fields.string("id").filter(|id| !id.trim().is_empty()) else {
            fields
                .issues()
                .push(format!("ignoring {label}: a setting needs an `id`"));
            continue;
        };
        let setting_type = fields
            .string("type")
            .unwrap_or_else(|| "string".to_string());
        let mut prop = Map::new();
        match setting_type.as_str() {
            "boolean" => {
                prop.insert("type".into(), Value::String("boolean".into()));
            }
            "integer" => {
                prop.insert("type".into(), Value::String("integer".into()));
            }
            "number" => {
                prop.insert("type".into(), Value::String("number".into()));
            }
            "secret" => {
                prop.insert("type".into(), Value::String("string".into()));
                prop.insert("x-secret".into(), Value::Bool(true));
            }
            "stringList" | "string-list" => {
                prop.insert("type".into(), Value::String("array".into()));
                let mut items_schema = Map::new();
                items_schema.insert("type".into(), Value::String("string".into()));
                prop.insert("items".into(), Value::Object(items_schema));
            }
            "select" => {
                prop.insert("type".into(), Value::String("string".into()));
                let options = fields.strings("options");
                if !options.is_empty() {
                    prop.insert(
                        "enum".into(),
                        Value::Array(options.into_iter().map(Value::String).collect()),
                    );
                }
            }
            _ => {
                prop.insert("type".into(), Value::String("string".into()));
            }
        }
        if let Some(title) = fields.string("label") {
            prop.insert("title".into(), Value::String(title));
        }
        if let Some(description) = fields.string("description") {
            prop.insert("description".into(), Value::String(description));
        }
        if let Some(default) = object.get("default") {
            prop.insert("default".into(), default.clone());
        }
        if let Some(min) = object.get("min").and_then(Value::as_f64) {
            if let Some(num) = serde_json::Number::from_f64(min) {
                prop.insert("minimum".into(), Value::Number(num));
            }
        }
        if let Some(max) = object.get("max").and_then(Value::as_f64) {
            if let Some(num) = serde_json::Number::from_f64(max) {
                prop.insert("maximum".into(), Value::Number(num));
            }
        }
        properties.insert(id, Value::Object(prop));
    }
    if properties.is_empty() {
        return None;
    }
    let mut schema = Map::new();
    schema.insert("type".into(), Value::String("object".into()));
    schema.insert("properties".into(), Value::Object(properties));
    Some(schema)
}

fn string_map(fields: &mut Fields<'_>, key: &str) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    let Some(object) = fields.object(key) else {
        return map;
    };
    let entries: Vec<(String, Value)> =
        object.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
    for (entry_key, value) in entries {
        match value.as_str() {
            Some(text) => {
                map.insert(entry_key, text.to_string());
            }
            None => fields.issue(
                &format!("{key}.{entry_key}"),
                &format!("expected a string, found {}", kind(&value)),
            ),
        }
    }
    map
}
