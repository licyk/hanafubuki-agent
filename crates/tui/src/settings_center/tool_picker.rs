//! Tool names suitable for the field being edited. Server policies use the
//! original MCP name, while role and history settings use the model alias.

use super::editor::{LineEditor, ListState};
use super::render::Row;
use super::{Effect, Page};
use hanafubuki_agent_client_types::SettingsCatalog;
use hanafubuki_agent_foundation::settings::{
    SettingChoice, SettingKind, SettingPicker, SettingSpec, SettingValue,
};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

#[derive(Clone)]
pub(super) struct ToolField {
    names: Vec<String>,
    value: RuleValue,
}

#[derive(Clone)]
enum RuleValue {
    Matcher,
    Name,
    Policy {
        label: String,
        choices: Vec<SettingChoice>,
    },
    Limit,
}

impl ToolField {
    pub(super) fn for_field(
        catalog: &SettingsCatalog,
        collection: &str,
        record: Option<&str>,
        spec: &SettingSpec,
    ) -> Option<Self> {
        let choices = &catalog.tool_choices;
        let value = match spec.picker.as_ref()? {
            SettingPicker::AgentTools => {
                let mut names = choices.agent.clone();
                names.extend(choices.plugins.iter().cloned());
                names.extend(choices.providers.iter().cloned());
                names.sort();
                names.dedup();
                return Some(Self {
                    names,
                    value: RuleValue::Name,
                });
            }
            SettingPicker::NamedTools { names } => {
                return Some(Self {
                    names: names.clone(),
                    value: RuleValue::Name,
                })
            }
            SettingPicker::Plugins => {
                // The rows the Agent runs, as its `plugins` collection
                // lists them; one that cannot be turned off is left out.
                let plugins = catalog.collections.iter().find(|c| c.id == "plugins")?;
                return Some(Self {
                    names: plugins
                        .records
                        .iter()
                        .filter(|record| record.read_only.is_none())
                        .map(|record| record.id.clone())
                        .collect(),
                    value: RuleValue::Name,
                });
            }
            SettingPicker::McpTools => RuleValue::Name,
            SettingPicker::McpToolPolicy { policy_key } => {
                let policy = catalog
                    .collections
                    .iter()
                    .find(|c| c.id == collection)?
                    .record
                    .iter()
                    .find(|s| s.key == *policy_key)?;
                let SettingKind::Choice { values } = &policy.kind else {
                    return None;
                };
                RuleValue::Policy {
                    label: policy.label.clone(),
                    choices: values.clone(),
                }
            }
            SettingPicker::McpToolConcurrency => RuleValue::Limit,
            _ => return None,
        };
        let server = record.map(|id| {
            if collection == "pluginMcp" {
                id.split_once('/').map_or(id, |(_, server)| server)
            } else {
                id
            }
        });
        Some(Self {
            names: server
                .and_then(|id| choices.mcp.get(id))
                .cloned()
                .unwrap_or_default(),
            value,
        })
    }

    pub(super) fn include_server_settings(&mut self, value: impl Fn(&str) -> Option<SettingValue>) {
        for key in [
            "enabledTools",
            "disabledTools",
            "toolApprovalPolicies",
            "toolExposurePolicies",
            "toolMaximumConcurrentCalls",
        ] {
            if let Some(SettingValue::TextList(items)) = value(key) {
                self.names.extend(items.into_iter().filter_map(|item| {
                    if matches!(key, "enabledTools" | "disabledTools") {
                        Some(item)
                    } else {
                        item.rsplit_once('=')
                            .map(|(name, _)| name.trim().to_string())
                    }
                }));
            }
        }
    }

    pub(super) fn open(
        &self,
        spec: &SettingSpec,
        at: usize,
        items: &[String],
        edit: Option<usize>,
    ) -> Effect {
        let mut names = self.names.clone();
        let mut picker = ToolPicker {
            key: spec.key.clone(),
            at,
            field: self.value.clone(),
            names: Vec::new(),
            query: String::new(),
            tool: None,
            editor: None,
            list: ListState::default(),
        };
        names.extend(items.iter().map(|item| picker.name_of(item).to_owned()));
        names.sort();
        names.dedup();
        picker.names = names;
        if let Some(item) = edit.and_then(|i| items.get(i)) {
            if !matches!(self.value, RuleValue::Name) {
                picker.select(picker.name_of(item).to_owned(), items);
            }
        }
        Effect::Push(Box::new(Page::Tool(picker)))
    }

    pub(super) fn has_value(&self) -> bool {
        !matches!(self.value, RuleValue::Name)
    }
}

pub(super) struct ToolPicker {
    pub(super) key: String,
    pub(super) at: usize,
    field: RuleValue,
    names: Vec<String>,
    query: String,
    tool: Option<String>,
    pub(super) editor: Option<LineEditor>,
    pub(super) list: ListState,
}

impl ToolPicker {
    pub(super) fn hook_matcher(key: String, at: usize, names: &[String]) -> Self {
        Self {
            key,
            at,
            field: RuleValue::Matcher,
            names: names.to_vec(),
            query: String::new(),
            tool: None,
            editor: None,
            list: ListState::default(),
        }
    }

    fn name_of<'a>(&self, item: &'a str) -> &'a str {
        if matches!(self.field, RuleValue::Policy { .. } | RuleValue::Limit) {
            if let Some((name, _)) = item.rsplit_once('=') {
                return name.trim();
            }
        }
        item
    }

    fn rule_value<'a>(&self, tool: &str, items: &'a [String]) -> Option<&'a str> {
        items
            .iter()
            .find(|item| self.name_of(item) == tool)?
            .rsplit_once('=')
            .map(|(_, value)| value.trim())
    }

    pub(super) fn subtitle(&self) -> String {
        if let Some(tool) = &self.tool {
            return tool.clone();
        }
        if self.query.is_empty() {
            if self.names.is_empty() {
                return "No tools discovered. Type a tool name or Esc to go back.".into();
            }
            return "Type to filter tools, or enter a custom name.".into();
        }
        format!("Search: {}", self.query)
    }

    pub(super) fn columns(&self) -> (&str, &str) {
        match (&self.tool, &self.field) {
            (Some(_), RuleValue::Policy { label, .. }) => (label, "Status"),
            (Some(_), RuleValue::Limit) => ("Setting", "Value"),
            _ => ("Tool", "Status"),
        }
    }

    fn matches(&self) -> Vec<&str> {
        let query = self.query.to_lowercase();
        let mut names: Vec<_> = self
            .names
            .iter()
            .filter(|name| name.to_lowercase().contains(&query))
            .map(String::as_str)
            .collect();
        let typed = self.query.trim();
        if !typed.is_empty() && !names.contains(&typed) {
            names.push(typed);
        }
        names
    }

    pub(super) fn view<'a>(&'a self, items: &[String]) -> Vec<Row<'a>> {
        if let Some(tool) = &self.tool {
            if let RuleValue::Policy { choices, .. } = &self.field {
                let current = self.rule_value(tool, items);
                return choices
                    .iter()
                    .map(|c| {
                        let status = if current == Some(c.value.as_str()) {
                            "Current"
                        } else {
                            ""
                        };
                        Row::open(&c.label, status, "")
                    })
                    .collect();
            }
            let mut row = Row::open("Maximum concurrent calls", "", "");
            row.editor = self.editor.as_ref();
            return vec![row];
        }
        let configured: std::collections::HashSet<_> =
            items.iter().map(|item| self.name_of(item)).collect();
        let mut rows: Vec<_> = self
            .matches()
            .into_iter()
            .map(|name| {
                let label = if configured.contains(name) {
                    "Configured"
                } else if self
                    .names
                    .binary_search_by(|n| n.as_str().cmp(name))
                    .is_err()
                {
                    "Custom"
                } else {
                    "Available"
                };
                Row::open(name, label, "")
            })
            .collect();
        if matches!(self.field, RuleValue::Matcher) {
            let manual = items.first().is_some_and(|matcher| {
                !matcher.is_empty() && self.names.binary_search(matcher).is_err()
            });
            rows.push(Row::open(
                "Type a matcher…",
                if manual { "Configured" } else { "" },
                "",
            ));
        }
        rows
    }

    pub(super) fn handle_key(&mut self, key: KeyEvent, items: &[String]) -> Effect {
        if let Some(editor) = self.editor.as_mut() {
            return match editor.handle_key(key) {
                Some(true) => {
                    let value = editor.field().text().trim().to_string();
                    self.save(items, Some(&value))
                }
                Some(false) => Effect::Pop,
                None => Effect::None,
            };
        }
        if key.code == KeyCode::Esc {
            return Effect::Pop;
        }
        if self.tool.is_some() {
            if let RuleValue::Policy { choices, .. } = &self.field {
                if key.code == KeyCode::Enter {
                    return choices
                        .get(self.list.selected)
                        .map_or(Effect::None, |c| self.save(items, Some(&c.value)));
                }
                self.list.navigate(key, choices, |_| true);
            }
        } else {
            match key.code {
                KeyCode::Enter => {
                    if let Some(name) = self
                        .matches()
                        .get(self.list.selected)
                        .map(|s| s.to_string())
                    {
                        return self.select(name, items);
                    }
                    if matches!(self.field, RuleValue::Matcher) {
                        return Effect::Type(self.at);
                    }
                }
                KeyCode::Char(c)
                    if !key
                        .modifiers
                        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
                {
                    self.paste(&c.to_string())
                }
                KeyCode::Backspace => {
                    self.query.pop();
                    self.list = ListState::default();
                }
                _ => {
                    let count = self.matches().len()
                        + usize::from(matches!(self.field, RuleValue::Matcher));
                    self.list.navigate(key, &vec![(); count], |_| true);
                }
            }
        }
        Effect::None
    }

    pub(super) fn paste(&mut self, text: &str) {
        if let Some(editor) = self.editor.as_mut() {
            editor.paste(text)
        } else if self.tool.is_none() {
            self.query.push_str(text);
            self.list = ListState::default();
        }
    }

    fn select(&mut self, name: String, items: &[String]) -> Effect {
        let value = self.rule_value(&name, items);
        match &self.field {
            RuleValue::Matcher => {
                return Effect::Edit {
                    key: self.key.clone(),
                    value: name.into(),
                    at: Some(self.at),
                    pop: true,
                }
            }
            RuleValue::Name => {
                self.tool = Some(name);
                return self.save(items, None);
            }
            RuleValue::Policy { choices, .. } => {
                self.list = ListState::at(
                    choices
                        .iter()
                        .position(|c| Some(c.value.as_str()) == value)
                        .unwrap_or(0),
                )
            }
            RuleValue::Limit => {
                let spec = SettingSpec::new(
                    &self.key,
                    "Maximum concurrent calls",
                    SettingKind::Text {
                        maximum_chars: None,
                        nullable: false,
                        secret: false,
                    },
                );
                self.editor = Some(LineEditor::new(
                    &spec,
                    value.map(|v| SettingValue::Text(v.into())).as_ref(),
                ));
                self.list = ListState::default();
            }
        }
        self.tool = Some(name);
        Effect::None
    }

    fn save(&self, items: &[String], value: Option<&str>) -> Effect {
        let Some(tool) = &self.tool else {
            return Effect::None;
        };
        let mut changed = items.to_vec();
        let rule = value.map_or_else(|| tool.clone(), |v| format!("{tool}={v}"));
        if let Some(item) = changed.iter_mut().find(|item| self.name_of(item) == tool) {
            if *item == rule {
                return Effect::Pop;
            }
            *item = rule;
        } else {
            changed.push(rule);
        }
        Effect::Edit {
            key: self.key.clone(),
            value: changed.into(),
            at: Some(self.at),
            pop: true,
        }
    }
}
