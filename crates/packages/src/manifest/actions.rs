//! Resolve manifest-local command references before a package is mounted.
use super::fields::Fields;
use hanafubuki_agent_extension_types::{ActionInput, ActionPlacement, ExtensionReport};
use serde::Deserialize;
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq)]
pub struct PackageUserAction {
    pub id: String,
    pub title: String,
    pub input: ActionInput,
    pub status_field: Option<hanafubuki_agent_extension_types::StatusField>,
    pub placements: Vec<ActionPlacement>,
    pub handler: PackageActionHandler,
}
#[derive(Clone, Debug, PartialEq)]
pub enum PackageActionHandler {
    Guest(String),
    Report(ExtensionReport),
}

#[derive(Deserialize)]
struct Action {
    id: String,
    #[serde(default)]
    input: ActionInput,
    result: Option<String>,
}

#[derive(Deserialize)]
struct Command {
    id: String,
    title: String,
    #[serde(rename = "statusField")]
    status_field: Option<hanafubuki_agent_extension_types::StatusField>,
    placements: Vec<ActionPlacement>,
    action: Option<String>,
    report: Option<ExtensionReport>,
}

pub(super) fn read(fields: &mut Fields<'_>, has_runtime: bool) -> Vec<PackageUserAction> {
    let mut actions = BTreeMap::new();
    for action in super::code::list(fields, "actions", decode::<Action>) {
        if !has_runtime
            || action
                .result
                .as_deref()
                .is_some_and(|result| result != "report")
        {
            fields.issue(
                "actions",
                &format!("{} needs a runtime and report result", action.id),
            );
            continue;
        }
        if actions.contains_key(&action.id) {
            fields.issue("actions", &format!("duplicate action {}", action.id));
            continue;
        }
        actions.insert(action.id, action.input);
    }
    let mut ids = BTreeSet::new();
    let mut out = Vec::new();
    for cmd in super::code::list(fields, "uiCommands", decode::<Command>) {
        if cmd.id.is_empty() || cmd.id.chars().any(|c| c.is_whitespace() || c == ':') {
            fields.issue(
                "uiCommands",
                "command IDs must form one unqualified slash command",
            );
            continue;
        }
        let (input, handler) = match (cmd.action, cmd.report) {
            (Some(name), None) if actions.contains_key(&name) => {
                (actions[&name], PackageActionHandler::Guest(name))
            }
            (None, Some(report)) => (ActionInput::None, PackageActionHandler::Report(report)),
            _ => {
                fields.issue(
                    "uiCommands",
                    &format!("{} needs a declared action or a static report", cmd.id),
                );
                continue;
            }
        };
        if actions.contains_key(&cmd.id)
            && !matches!(&handler,PackageActionHandler::Guest(name) if name==&cmd.id)
            || !ids.insert(cmd.id.clone())
        {
            fields.issue("uiCommands", &format!("duplicate command {}", cmd.id));
            continue;
        }
        out.push(PackageUserAction {
            id: cmd.id,
            title: cmd.title,
            input,
            placements: cmd.placements,
            status_field: cmd.status_field,
            handler,
        });
    }
    for (id, input) in actions {
        if !ids.contains(&id) {
            out.push(PackageUserAction {
                id: id.clone(),
                title: id.clone(),
                input,
                placements: vec![],
                status_field: None,
                handler: PackageActionHandler::Guest(id),
            });
        }
    }
    out
}

fn decode<T: serde::de::DeserializeOwned>(
    object: &Map<String, Value>,
    label: &str,
    issues: &mut Vec<String>,
) -> Option<T> {
    serde_json::from_value(Value::Object(object.clone()))
        .map_err(|err| issues.push(format!("ignoring {label}: {err}")))
        .ok()
}
