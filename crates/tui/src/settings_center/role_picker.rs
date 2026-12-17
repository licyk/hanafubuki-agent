//! A single role chosen from the usable roles, or typed as a name.

use super::editor::ListState;
use super::render::Row;
use super::Effect;
use hanafubuki_agent_client_types::SettingsCatalog;
use hanafubuki_agent_foundation::settings::{SettingSpec, SettingValue};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use serde_json::Value;

struct RoleOption {
    name: String,
    source: String,
    description: String,
}

pub(super) struct RolePicker {
    key: String,
    at: usize,
    options: Vec<RoleOption>,
    query: String,
    current: Option<String>,
    pub(super) list: ListState,
}

impl RolePicker {
    pub(super) fn new(
        catalog: &SettingsCatalog,
        spec: &SettingSpec,
        at: usize,
        current_role: Option<&str>,
        current: Option<&str>,
    ) -> Self {
        let mut options = catalog
            .collections
            .iter()
            .find(|collection| collection.id == "roles")
            .map(|collection| {
                collection
                    .records
                    .iter()
                    .filter(|record| {
                        record.state.as_deref() != Some("unusable")
                            && Some(record.id.as_str()) != current_role
                    })
                    .map(|record| RoleOption {
                        name: record.id.clone(),
                        source: record.summary.clone(),
                        description: match record.values.get("description") {
                            Some(SettingValue::Text(description)) => description.clone(),
                            _ => String::new(),
                        },
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        options.sort_by(|left, right| left.name.cmp(&right.name));
        let selected = current
            .and_then(|current| options.iter().position(|option| option.name == current))
            .unwrap_or(0);
        Self {
            key: spec.key.clone(),
            at,
            options,
            query: String::new(),
            current: current.map(str::to_string),
            list: ListState::at(selected),
        }
    }

    pub(super) fn subtitle(&self) -> String {
        if !self.query.is_empty() {
            return format!("Search: {}", self.query);
        }
        if self.options.is_empty() {
            return "No roles found. Type a role name or Esc to go back.".into();
        }
        "Type to filter roles, or enter a custom name.".into()
    }

    pub(super) fn columns(&self) -> (&str, &str) {
        ("Role", "Status")
    }

    fn matches(&self) -> Vec<&str> {
        let query = self.query.to_lowercase();
        let mut names: Vec<&str> = self
            .options
            .iter()
            .filter(|option| option.name.to_lowercase().contains(&query))
            .map(|option| option.name.as_str())
            .collect();
        let typed = self.query.trim();
        if !typed.is_empty() && !names.contains(&typed) {
            names.push(typed);
        }
        names
    }

    pub(super) fn view(&self) -> Vec<Row<'static>> {
        self.matches()
            .into_iter()
            .map(|name| {
                let option = self.options.iter().find(|option| option.name == name);
                let status = if self.current.as_deref() == Some(name) {
                    "Current"
                } else if option.is_none() {
                    "Custom"
                } else {
                    "Available"
                };
                let description = match option {
                    Some(option) if option.description.is_empty() => option.source.clone(),
                    Some(option) if option.source.is_empty() => option.description.clone(),
                    Some(option) => format!("{} · {}", option.source, option.description),
                    None => "Use this role name".to_string(),
                };
                let mut row = Row::open(name, status, &description);
                row.enter = "select";
                row
            })
            .collect()
    }

    pub(super) fn handle_key(&mut self, key: KeyEvent) -> Effect {
        match key.code {
            KeyCode::Esc => Effect::Pop,
            KeyCode::Enter => {
                let Some(name) = self
                    .matches()
                    .get(self.list.selected)
                    .map(|s| s.to_string())
                else {
                    return Effect::None;
                };
                Effect::Edit {
                    key: self.key.clone(),
                    value: Value::String(name),
                    at: Some(self.at),
                    pop: true,
                }
            }
            KeyCode::Char(character)
                if !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
            {
                self.query.push(character);
                self.list = ListState::default();
                Effect::None
            }
            KeyCode::Backspace => {
                self.query.pop();
                self.list = ListState::default();
                Effect::None
            }
            _ => {
                let count = self.matches().len();
                self.list.navigate(key, &vec![(); count], |_| true);
                Effect::None
            }
        }
    }

    pub(super) fn paste(&mut self, text: &str) {
        self.query.push_str(text);
        self.list = ListState::default();
    }
}
