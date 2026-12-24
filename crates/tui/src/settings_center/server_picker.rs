//! A named remote server's Provider, or one of its Provider's models: what
//! the server itself offered, or an id typed in. The options are read over
//! a connection to that server (see `agent_bridge::remote_servers`), so a
//! server that cannot be reached still takes a typed id and says why.

use super::editor::ListState;
use super::render::Row;
use super::Effect;
use crate::agent_bridge::remote_servers::{ServerChoice, ServerOptions};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use serde_json::Value;

pub(super) struct ServerPicker {
    key: String,
    at: usize,
    /// The server the options belong to.
    server: String,
    /// `None`: the server's Providers; `Some(provider)`: its models.
    provider: Option<String>,
    /// What the server answered; empty while it is asked.
    options: Vec<ServerChoice>,
    /// Why nothing was offered (`None` while it is asked, or when it
    /// answered).
    error: Option<String>,
    query: String,
    current: Option<String>,
    pub(super) list: ListState,
}

impl ServerPicker {
    /// The page for the field `spec`'s key of the record `server`'s form,
    /// with nothing asked yet.
    pub(super) fn new(
        spec_key: String,
        at: usize,
        server: String,
        provider: Option<String>,
        current: Option<String>,
    ) -> Self {
        Self {
            key: spec_key,
            at,
            server,
            provider,
            options: Vec::new(),
            error: None,
            query: String::new(),
            current,
            list: ListState::default(),
        }
    }

    /// What the server answered: the list, or why it listed nothing.
    pub(super) fn answered(&mut self, options: ServerOptions) {
        if options.server != self.server || options.provider != self.provider {
            return;
        }
        match options.result {
            Ok(options) => {
                self.error = None;
                self.options = options;
            }
            Err(error) => {
                self.error = Some(error);
                self.options = Vec::new();
            }
        }
        let selected = self
            .current
            .as_deref()
            .and_then(|current| self.matches().iter().position(|name| *name == current))
            .unwrap_or(0);
        self.list = ListState::at(selected);
    }

    pub(super) fn subtitle(&self) -> String {
        if !self.query.is_empty() {
            return format!("Search: {}", self.query);
        }
        if let Some(error) = &self.error {
            return format!("The server did not list any ({error}). Type an id or Esc to go back.");
        }
        if self.options.is_empty() {
            return "Waiting for the server, or type an id. Esc goes back.".into();
        }
        "Type to filter, or enter a custom id.".into()
    }

    pub(super) fn columns(&self) -> (&str, &str) {
        match self.provider {
            None => ("Provider", "Status"),
            Some(_) => ("Model", "Status"),
        }
    }

    /// The ids offered, filtered by the query, with the typed text as a
    /// custom entry when it names none of them.
    fn matches(&self) -> Vec<&str> {
        let query = self.query.to_lowercase();
        let mut names: Vec<&str> = self
            .options
            .iter()
            .filter(|option| option.disabled.is_none())
            .filter(|option| option.value.to_lowercase().contains(&query))
            .map(|option| option.value.as_str())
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
                let option = self.options.iter().find(|option| option.value == name);
                let status = match (option, self.current.as_deref() == Some(name)) {
                    (Some(option), _) if option.disabled.is_some() => "Unavailable",
                    (_, true) => "Current",
                    (None, _) => "Custom",
                    (Some(_), _) => "Available",
                };
                let description = match option {
                    Some(option) if option.label != option.value => option
                        .disabled
                        .clone()
                        .unwrap_or_else(|| option.label.clone()),
                    Some(option) => option.disabled.clone().unwrap_or_default(),
                    None => "Use the typed id".to_string(),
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
                    .map(|name| (*name).to_string())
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

    /// The server whose list this page shows.
    pub(super) fn server(&self) -> &str {
        &self.server
    }

    /// The Provider whose models this page shows, `None` for the server's
    /// Providers.
    pub(super) fn provider(&self) -> Option<&str> {
        self.provider.as_deref()
    }
}
