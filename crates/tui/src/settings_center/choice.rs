// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! Choices, action reviews and user-requested inspection of a value.

use super::editor::ListState;
use super::render::{Row, RowStyle};
use super::Effect;
use crate::model_facts::{effort_options, EffortValue};
use hanafubuki_agent_client_types::SettingsActionRequest;
use hanafubuki_agent_foundation::settings::{SettingKind, SettingSpec, SettingValue};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use serde_json::Value;

/// Codex's child picker: a choice's values, or a confirmation.
pub(super) struct ChoicePage {
    pub(super) title: String,
    pub(super) subtitle: String,
    pub(super) options: Vec<ChoiceOption>,
    pub(super) list: ListState,
    purpose: Purpose,
}

pub(super) struct ChoiceOption {
    pub(super) label: String,
    /// The value it sets; `None` for a value typed in the field's row.
    pub(super) value: Option<Value>,
    /// Why it cannot be chosen, or what it is.
    pub(super) disabled: Option<String>,
    pub(super) description: Option<String>,
    pub(super) current: bool,
}

const HIDDEN_KEY:&str = "Hidden. Copy this key to the sending peer now. Only its digest is stored. Closing this page forgets the key.";

enum Purpose {
    /// The field `key` of the page at `at` takes the value chosen.
    Edit { key: String, at: usize },
    /// The action runs when the second option is chosen.
    Confirm(Box<SettingsActionRequest>),
    Inspect {
        value: String,
        secret: bool,
        shown: bool,
    },
}

impl ChoicePage {
    /// The values of `spec`, the current one selected, for the field of
    /// the page at `at`: a choice's, or the efforts a choice-or-text
    /// offers (`effort_options`).
    pub(super) fn edit(spec: &SettingSpec, value: Option<&SettingValue>, at: usize) -> Self {
        let current = match value {
            Some(SettingValue::Text(text)) => Some(text.as_str()),
            _ => None,
        };
        let options: Vec<ChoiceOption> = match &spec.kind {
            SettingKind::Choice { values } => values
                .iter()
                .map(|choice| ChoiceOption {
                    label: choice.label.clone(),
                    value: Some(Value::String(choice.value.clone())),
                    disabled: choice.disabled.clone(),
                    description: None,
                    current: current == Some(choice.value.as_str()),
                })
                .collect(),
            SettingKind::ChoiceOrText {
                values, nullable, ..
            } => effort_options(values, current)
                .into_iter()
                .filter(|option| *nullable || option.value != EffortValue::Default)
                .map(|option| ChoiceOption {
                    value: match option.value {
                        EffortValue::Level(ref level) => Some(Value::String(level.clone())),
                        EffortValue::Default => Some(Value::Null),
                        EffortValue::Custom => None,
                    },
                    label: option.label,
                    disabled: None,
                    description: match &option.value {
                        EffortValue::Default => spec
                            .help
                            .clone()
                            .or_else(|| option.description.map(str::to_string)),
                        _ => option.description.map(str::to_string),
                    },
                    current: option.current,
                })
                .collect(),
            _ => unreachable!("a choice page is opened for a choice"),
        };
        let selected = options
            .iter()
            .position(|option| option.current)
            .or_else(|| options.iter().position(|option| option.disabled.is_none()))
            .unwrap_or(0);
        Self {
            title: spec.label.clone(),
            subtitle: spec.summary.clone(),
            options,
            list: ListState::at(selected),
            purpose: Purpose::Edit {
                key: spec.key.clone(),
                at,
            },
        }
    }

    /// Asks before `request` runs: Cancel, selected, or `label`.
    pub(super) fn confirm(label: &str, subject: &str, request: SettingsActionRequest) -> Self {
        Self {
            title: format!("{label}?"),
            subtitle: subject.to_string(),
            options: vec![Self::action("Cancel"), Self::action(label)],
            list: ListState::default(),
            purpose: Purpose::Confirm(Box::new(request)),
        }
    }

    fn action(label: &str) -> ChoiceOption {
        ChoiceOption {
            label: label.to_string(),
            value: Some(Value::Null),
            disabled: None,
            description: None,
            current: false,
        }
    }

    pub(super) fn inspect(title: &str, value: String, secret: bool) -> Self {
        let mut options = vec![Self::action("Copy"), Self::action("Done")];
        if secret {
            options.insert(0, Self::action("Show (ctrl+r)"));
        }
        Self {
            title: title.into(),
            subtitle: if secret {
                HIDDEN_KEY.into()
            } else {
                value.clone()
            },
            options,
            list: ListState::default(),
            purpose: Purpose::Inspect {
                value,
                secret,
                shown: false,
            },
        }
    }

    pub(super) fn inspected(&self) -> Option<&str> {
        match &self.purpose {
            Purpose::Inspect { value, .. } => Some(value),
            _ => None,
        }
    }

    pub(super) fn expanded(&self) -> bool {
        matches!(self.purpose, Purpose::Inspect { .. } | Purpose::Confirm(_))
    }

    pub(super) fn handle_key(&mut self, key: KeyEvent) -> Effect {
        match key.code {
            KeyCode::Char('r')
                if crate::key_hint::ctrl(KeyCode::Char('r')).is_press(key)
                    && matches!(self.purpose, Purpose::Inspect { secret: true, .. }) =>
            {
                self.list.selected = 0;
                self.choose()
            }
            KeyCode::Esc => Effect::Pop,
            KeyCode::Enter | KeyCode::Char(' ') => self.choose(),
            KeyCode::Char(digit @ '1'..='9') if key.modifiers == KeyModifiers::NONE => {
                let index = digit as usize - '1' as usize;
                if index < self.options.len() {
                    self.list.selected = index;
                    return self.choose();
                }
                Effect::None
            }
            _ => {
                self.list
                    .navigate(key, &self.options, |option| option.disabled.is_none());
                Effect::None
            }
        }
    }

    /// The selected option taken.
    pub(super) fn choose(&mut self) -> Effect {
        let Some(option) = self.options.get(self.list.selected) else {
            return Effect::None;
        };
        if option.disabled.is_some() {
            return Effect::None;
        }
        match (&mut self.purpose, &option.value) {
            (
                Purpose::Inspect {
                    value,
                    secret,
                    shown,
                },
                _,
            ) => match self.list.selected {
                0 if *secret => {
                    *shown = !*shown;
                    self.subtitle = if *shown {
                        value.clone()
                    } else {
                        HIDDEN_KEY.into()
                    };
                    self.options[0].label = if *shown {
                        "Hide (ctrl+r)"
                    } else {
                        "Show (ctrl+r)"
                    }
                    .into();
                    Effect::None
                }
                n if n == usize::from(*secret) => Effect::CopyValue,
                _ => Effect::Pop,
            },
            (Purpose::Edit { key, at }, Some(value)) => Effect::Edit {
                key: key.clone(),
                value: value.clone(),
                at: Some(*at),
                pop: true,
            },
            (Purpose::Edit { at, .. }, None) => Effect::Type(*at),
            (Purpose::Confirm(_), _) if self.list.selected == 0 => Effect::Pop,
            (Purpose::Confirm(request), _) => Effect::Run {
                request: (**request).clone(),
                pop: true,
            },
        }
    }

    pub(super) fn view(&self) -> Vec<Row<'static>> {
        self.options
            .iter()
            .enumerate()
            .map(|(index, option)| {
                let mut label = format!("{}. {}", index + 1, option.label);
                if option.current {
                    label.push_str(" (current)");
                }
                let description = option.disabled.as_ref().or(option.description.as_ref());
                let mut row = Row::open(&label, "", description.map_or("", String::as_str));
                row.enter = if option.value.is_some() {
                    "select"
                } else {
                    "type"
                };
                if option.disabled.is_some() {
                    row.style = RowStyle::Disabled;
                }
                row
            })
            .collect()
    }
}
