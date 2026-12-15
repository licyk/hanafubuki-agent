// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! The editors: a row's one-line editor for a text, a number or a path;
//! Codex's child picker for a choice (`(current)`, disabled values with
//! their reasons), for a choice-or-text (its values, Default, and Custom,
//! which types one in the row's editor) and for a confirmation; and a
//! list of texts, each item a row, added, edited and removed one at a time.

use hanafubuki_agent_client_types::SettingsActionRequest;
use hanafubuki_agent_foundation::settings::{SettingKind, SettingSpec, SettingValue};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use serde_json::Value;

use super::render::{Row, RowStyle};
use super::values::editable_text;
use super::Effect;
use crate::bottom_pane::TextField;
use crate::model_facts::{effort_options, EffortValue};

/// The selected row of a list, and the first one shown.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct ListState {
    pub(super) selected: usize,
    pub(super) scroll: usize,
    viewport: usize,
}

impl ListState {
    pub(super) fn at(selected: usize) -> Self {
        Self {
            selected,
            scroll: 0,
            viewport: 0,
        }
    }

    /// The first row that can be selected.
    pub(super) fn first<T>(rows: &[T], selectable: impl Fn(&T) -> bool) -> Self {
        Self::at(rows.iter().position(selectable).unwrap_or(0))
    }

    /// Up, Down, Page Up, Page Down, Home and End, over the rows that can
    /// be selected.
    pub(super) fn navigate<T>(
        &mut self,
        key: KeyEvent,
        rows: &[T],
        selectable: impl Fn(&T) -> bool,
    ) {
        let candidates = rows
            .iter()
            .enumerate()
            .filter(|(_, row)| selectable(row))
            .map(|(index, _)| index)
            .collect::<Vec<_>>();
        let Some(&last) = candidates.last() else {
            return;
        };
        let current = candidates
            .iter()
            .position(|index| *index >= self.selected)
            .unwrap_or(candidates.len() - 1);
        let step = |by: isize| {
            let position = current.saturating_add_signed(by).min(candidates.len() - 1);
            candidates[position]
        };
        self.selected = match key.code {
            KeyCode::Up | KeyCode::Char('k') => step(-1),
            KeyCode::Down | KeyCode::Char('j') => step(1),
            KeyCode::PageUp => {
                let target = self.selected.saturating_sub(self.viewport.max(1));
                candidates[candidates
                    .partition_point(|i| *i <= target)
                    .saturating_sub(1)]
            }
            KeyCode::PageDown => {
                let target = self.selected.saturating_add(self.viewport.max(1));
                candidates
                    .get(candidates.partition_point(|i| *i < target))
                    .copied()
                    .unwrap_or(last)
            }
            KeyCode::Home => candidates[0],
            KeyCode::End => last,
            _ => return,
        };
    }

    /// The scroll that keeps the selected row among `height` rows, and the
    /// rows just above it that only label the ones below (a section's
    /// heading, a collection's issues): those are never selected, so
    /// scrolling up has to reach past the selection for them to be seen
    /// again. What fits goes above it, the selection staying in view.
    pub(super) fn keep_visible(&mut self, height: usize, rows: &[Row]) {
        let height = height.max(1);
        self.viewport = height;
        let count = rows.len();
        if count == 0 {
            self.selected = 0;
            self.scroll = 0;
            return;
        }
        self.selected = self.selected.min(count - 1);
        let mut labels = self.selected;
        while labels > 0 && !rows[labels - 1].selectable {
            labels -= 1;
        }
        let lowest = (self.selected + 1).saturating_sub(height);
        if self.scroll > labels {
            self.scroll = labels.max(lowest);
        } else if self.selected >= self.scroll + height {
            self.scroll = lowest;
        }
        self.scroll = self.scroll.min(count.saturating_sub(height));
    }
}

/// A text, a number or a path edited in its row. Enter checks it as the
/// write will; a refusal stays in the editor with its reason.
pub(super) struct LineEditor {
    pub(super) enable_manual_proxy: bool,
    concealed: Option<hanafubuki_agent_app_server_protocol::settings::SecretField>,
    field: TextField,
    pub(super) error: Option<String>,
    /// Sent, waiting for the answer.
    pub(super) waiting: bool,
}

impl LineEditor {
    pub(super) fn new(spec: &SettingSpec, value: Option<&SettingValue>) -> Self {
        let secret = matches!(spec.kind, SettingKind::Text { secret: true, .. });
        let text = editable_text(value);
        Self {
            enable_manual_proxy: false,
            concealed: None,
            field: if spec.multiline && !secret {
                TextField::multiline(&text)
            } else {
                TextField::new(&text, secret)
            },
            error: None,
            waiting: false,
        }
    }

    pub(super) fn concealed(
        mut self,
        field: Option<hanafubuki_agent_app_server_protocol::settings::SecretField>,
    ) -> Self {
        self.concealed = field;
        self
    }

    pub(super) fn reveal(&self, key: KeyEvent) -> Option<Effect> {
        if crate::key_hint::ctrl(KeyCode::Char('r')).is_press(key) {
            self.concealed.clone().map(Effect::Reveal)
        } else {
            None
        }
    }

    pub(super) fn show_secret(&mut self, text: &str) {
        self.field = TextField::new(text, true);
        self.field
            .input(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL));
        self.concealed = None;
    }

    pub(super) fn field(&self) -> &TextField {
        &self.field
    }

    /// `Some(true)` on Enter, `Some(false)` on Esc; other keys edit.
    pub(super) fn handle_key(&mut self, key: KeyEvent) -> Option<bool> {
        match key.code {
            KeyCode::Enter
                if self.field.is_multiline() && key.modifiers.contains(KeyModifiers::SHIFT) =>
            {
                self.paste("\n");
                None
            }
            KeyCode::Enter if self.concealed.is_some() => Some(false),
            KeyCode::Enter => Some(true),
            KeyCode::Esc => Some(false),
            _ => {
                self.field.input(key);
                if !self.field.text().is_empty() {
                    self.concealed = None;
                }
                self.error = None;
                None
            }
        }
    }

    pub(super) fn paste(&mut self, text: &str) {
        self.field.paste(text);
        if !self.field.text().is_empty() {
            self.concealed = None;
        }
        self.error = None;
    }

    /// The edit of `spec` as a change of the page `at` (the page itself
    /// when `None`), or why it cannot be.
    pub(super) fn submit(&mut self, spec: &SettingSpec, at: Option<usize>) -> Effect {
        match typed(spec, self.field.text()).and_then(|value| {
            if self.enable_manual_proxy && value.is_null() {
                return Err("Enter an address to enable the manual proxy".into());
            }
            spec.check(&value)?;
            Ok(value)
        }) {
            Ok(value) => {
                self.waiting = true;
                if self.enable_manual_proxy {
                    use super::{SettingChange, SettingWriteOp, SettingsWrite};
                    return Effect::Write(SettingsWrite {
                        changes: [
                            (spec.key.clone(), value),
                            ("network.proxyMode".into(), Value::from("manual")),
                        ]
                        .into_iter()
                        .map(|(key, value)| SettingChange {
                            key,
                            op: SettingWriteOp::Set(value),
                        })
                        .collect(),
                    });
                }
                Effect::Edit {
                    key: spec.key.clone(),
                    value,
                    at,
                    pop: false,
                }
            }
            Err(error) => {
                self.error = Some(error);
                Effect::None
            }
        }
    }

    pub(super) fn refused(&mut self, error: &str) {
        self.waiting = false;
        self.error = Some(error.to_string());
    }
}

/// The text typed as a value of `spec`'s kind: empty is `null` for a
/// nullable text.
fn typed(spec: &SettingSpec, text: &str) -> Result<Value, String> {
    let trimmed = text.trim();
    match &spec.kind {
        SettingKind::Integer { .. } => trimmed
            .parse::<i64>()
            .map(Value::from)
            .map_err(|_| "Type an integer.".to_string()),
        SettingKind::Number { .. } => trimmed
            .parse::<f64>()
            .map(Value::from)
            .map_err(|_| "Type a number.".to_string()),
        SettingKind::Text { nullable: true, .. }
        | SettingKind::ChoiceOrText { nullable: true, .. }
            if text.is_empty() =>
        {
            Ok(Value::Null)
        }
        _ => Ok(Value::String(text.to_string())),
    }
}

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
                        EffortValue::Level(level) => Some(Value::String(level)),
                        EffortValue::Default => Some(Value::Null),
                        EffortValue::Custom => None,
                    },
                    label: option.label,
                    disabled: None,
                    description: option.description.map(str::to_string),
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

/// A list of texts: each item a row, Enter edits it, `d` removes it, and
/// the last row adds one. Each change is the field's new value at once.
pub(super) struct ListPage {
    pub(super) spec: Box<SettingSpec>,
    tools: Option<super::tool_picker::ToolField>,
    /// The page whose field it is.
    pub(super) at: usize,
    pub(super) list: ListState,
    /// The item being edited, `None` for a new one.
    pub(super) editor: Option<(Option<usize>, LineEditor)>,
}

impl ListPage {
    pub(super) fn columns(&self) -> Option<(&str, &str)> {
        self.tools
            .as_ref()
            .map(|_| ("Entry", self.spec.label.as_str()))
    }

    pub(super) fn new(
        spec: SettingSpec,
        at: usize,
        tools: Option<super::tool_picker::ToolField>,
    ) -> Self {
        Self {
            tools,
            spec: Box::new(spec),
            at,
            list: ListState::default(),
            editor: None,
        }
    }

    /// `items` is the field's value as its page shows it now.
    pub(super) fn handle_key_with(&mut self, key: KeyEvent, items: &[String]) -> Effect {
        if let Some((index, editor)) = self.editor.as_mut() {
            return match editor.handle_key(key) {
                Some(true) => {
                    let text = editor.field().text().trim().to_string();
                    let mut changed = items.to_vec();
                    match (*index, text.is_empty()) {
                        (Some(index), true) => {
                            changed.remove(index);
                        }
                        (Some(index), false) => changed[index] = text,
                        (None, true) => {
                            self.editor = None;
                            return Effect::None;
                        }
                        (None, false) => changed.push(text),
                    }
                    self.editor = None;
                    self.change(changed)
                }
                Some(false) => {
                    self.editor = None;
                    Effect::None
                }
                None => Effect::None,
            };
        }
        let count = items.len() + 1 + usize::from(self.tools.is_some());
        match key.code {
            KeyCode::Esc => Effect::Pop,
            KeyCode::Enter | KeyCode::Char('e')
                if key.code == KeyCode::Enter || self.tools.is_some() =>
            {
                let index = (self.list.selected < items.len()).then_some(self.list.selected);
                if key.code == KeyCode::Enter {
                    if let Some(tools) = &self.tools {
                        if self.list.selected == items.len()
                            || (index.is_some() && tools.has_value())
                        {
                            return tools.open(&self.spec, self.at, items, index);
                        }
                    }
                }
                let text = index.map(|index| SettingValue::Text(items[index].clone()));
                self.editor = Some((index, LineEditor::new(&self.item_spec(), text.as_ref())));
                Effect::None
            }
            KeyCode::Char('d') if self.list.selected < items.len() => {
                let mut changed = items.to_vec();
                changed.remove(self.list.selected);
                self.change(changed)
            }
            _ => {
                let rows = vec![(); count];
                self.list.navigate(key, &rows, |_| true);
                Effect::None
            }
        }
    }

    pub(super) fn paste(&mut self, text: &str) {
        if let Some((_, editor)) = self.editor.as_mut() {
            editor.paste(text);
        }
    }

    fn change(&self, items: Vec<String>) -> Effect {
        Effect::Edit {
            key: self.spec.key.clone(),
            value: Value::from(items),
            at: Some(self.at),
            pop: false,
        }
    }

    /// An item, as a plain text.
    fn item_spec(&self) -> SettingSpec {
        SettingSpec::new(
            self.spec.key.clone(),
            self.spec.label.clone(),
            SettingKind::Text {
                maximum_chars: None,
                secret: false,
                nullable: false,
            },
        )
    }

    pub(super) fn view<'a>(&'a self, items: &[String]) -> Vec<Row<'a>> {
        let editing = |index: Option<usize>| {
            self.editor
                .as_ref()
                .filter(|(edited, _)| *edited == index)
                .map(|(_, editor)| editor)
        };
        let mut rows = items
            .iter()
            .enumerate()
            .map(|(index, item)| {
                let mut row = Row::open(&format!("{}.", index + 1), item, "");
                if self.tools.as_ref().is_some_and(|t| t.has_value()) {
                    row.enter = "choose value";
                    row.shortcuts.push(('e', "type"));
                } else {
                    row.enter = "edit";
                }
                row.shortcuts.push(('d', "remove"));
                row.editor = editing(Some(index));
                row
            })
            .collect::<Vec<_>>();
        if self.tools.is_some() {
            rows.push(Row::open("Choose a tool…", "", ""));
        }
        let mut add = Row::open(
            if self.tools.is_some() {
                "+ Type an item manually"
            } else {
                "+ Add an item"
            },
            "",
            "",
        );
        add.enter = "add";
        add.editor = editing(None);
        rows.push(add);
        rows
    }
}
