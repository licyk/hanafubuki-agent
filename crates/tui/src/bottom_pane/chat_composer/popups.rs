// Modified from OpenAI Codex rust-v0.93.0 (Apache-2.0).

//! Slash command completion and delivery of asynchronous file matches.
//! Mention popup routing and completion live in the sibling mentions module.

use ratatui::crossterm::event::KeyCode;
use ratatui::crossterm::event::KeyEvent;
use ratatui::crossterm::event::KeyModifiers;

use super::ActivePopup;
use super::ChatComposer;
use super::CommandPopup;
use super::{InputResult, KeyRedraw};
use crate::app_event::AppEvent;
use crate::bottom_pane::footer::reset_mode_after_activity;
use crate::commands;
use crate::file_search::FileMatch;
use crate::history_cell;

use crate::bottom_pane::command_popup::CommandMatch;
use crate::bottom_pane::footer::DraftHints;

#[derive(Clone, Copy)]
enum Completion {
    Insert,
    Run { complete: bool },
    Queue,
    Keep,
}

impl Completion {
    fn label(self) -> Option<&'static str> {
        match self {
            Self::Insert => Some("complete"),
            Self::Run { .. } => Some("run"),
            Self::Queue => Some("queue"),
            Self::Keep => None,
        }
    }
}

impl ChatComposer {
    /// Whether a popup or the history search takes the keys.
    pub(crate) fn popup_active(&self) -> bool {
        !matches!(self.active_popup, ActivePopup::None) || self.history_search_active()
    }

    pub(crate) fn set_windows_setup(&mut self, supported: bool) {
        self.windows_setup = supported;
    }

    /// Turns `/name` off: the popup leaves it out, and typing it says so.
    pub(crate) fn disable_command(&mut self, name: &'static str) {
        if !self.disabled_commands.contains(&name) {
            self.disabled_commands.push(name);
        }
    }

    pub(crate) fn command_disabled(&self, name: &str) -> bool {
        self.disabled_commands.contains(&name)
    }

    /// Whether `/name` runs here: it is not turned off, and the scope has it.
    pub(crate) fn command_allowed(&self, name: &str) -> bool {
        self.access.allows(name)
            && !self.command_disabled(name)
            && self
                .command_scope
                .as_ref()
                .is_none_or(|scope| scope.contains(&name) || name.contains(':'))
    }

    /// Limits the commands to `scope` (`None`: every command): the popup
    /// lists only those, and typing another says it is unavailable here.
    pub(crate) fn set_command_scope(&mut self, scope: Option<&[&'static str]>) {
        self.command_scope = scope.map(<[_]>::to_vec);
    }

    /// The commands the popup leaves out: those turned off, and those
    /// outside the scope.
    fn hidden_commands(&self) -> Vec<String> {
        let mut hidden = self
            .disabled_commands
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>();
        if !self.windows_setup {
            hidden.push("setup-default-sandbox".into());
        }
        if let Some(scope) = &self.command_scope {
            hidden.extend(
                commands::choices()
                    .iter()
                    .map(|command| command.name.clone())
                    .filter(|name| !scope.contains(&name.as_str()) && !name.contains(':')),
            );
        }
        if self.access.notice().is_some() {
            hidden.extend(
                commands::choices()
                    .iter()
                    .filter(|cmd| !self.access.allows(&cmd.name))
                    .map(|cmd| cmd.name.clone()),
            );
        }
        hidden
    }

    pub(crate) fn insert_str(&mut self, text: &str) {
        self.direct_edit(|c| {
            c.replace_selection();
            c.insert_visible(text);
            c.sync_popups();
        });
    }

    /// Integrate results from an asynchronous file search.
    pub(crate) fn on_file_search_result(&mut self, query: String, matches: Vec<FileMatch>) {
        if let ActivePopup::Mention(popup) = &mut self.active_popup {
            popup.set_file_matches(&query, matches);
        }
    }

    pub(super) fn handle_key_event_with_slash_popup(
        &mut self,
        key_event: KeyEvent,
        now: std::time::Instant,
    ) -> (InputResult, KeyRedraw) {
        use crate::keymap::{self, Action};
        self.footer_mode = reset_mode_after_activity(self.footer_mode);
        let ActivePopup::Command(popup) = &mut self.active_popup else {
            unreachable!();
        };
        let done = (InputResult::None, KeyRedraw::REPAINT);
        match (key_event.code, key_event.modifiers) {
            (KeyCode::Up, _) | (KeyCode::Char('p'), KeyModifiers::CONTROL) => {
                popup.move_up();
                return done;
            }
            (KeyCode::Down, _) | (KeyCode::Char('n'), KeyModifiers::CONTROL) => {
                popup.move_down();
                return done;
            }
            (KeyCode::Esc, _) => {
                let text = self.textarea.text();
                let end = popup
                    .argument
                    .as_ref()
                    .map_or_else(|| command_end(text), |arg| arg.range.end);
                self.dismissed_command = Some(text[..end].into());
                self.active_popup = ActivePopup::None;
                return done;
            }
            _ => {}
        }
        let tab = keymap::matches(Action::Queue, &key_event);
        let submit = keymap::matches(Action::Submit, &key_event);
        let slash = key_event.code == KeyCode::Char('/')
            && key_event.modifiers.is_empty()
            && !self.paste_burst.is_active();
        if !tab && !submit && !slash {
            return self.handle_input_basic_with_time(key_event, now);
        }
        if key_event.kind != ratatui::crossterm::event::KeyEventKind::Press {
            return done;
        }
        match self.activate_command(tab, slash) {
            Some(input) => (input, KeyRedraw::REPAINT),
            None => self.handle_key_event_without_popup(key_event, now),
        }
    }

    pub(super) fn activate_command(&mut self, tab: bool, slash: bool) -> Option<InputResult> {
        let ActivePopup::Command(popup) = &self.active_popup else {
            return None;
        };
        let selected = popup.selected_item()?;
        if let Some(argument) = &popup.argument {
            if tab {
                let current = commands::argument_at(
                    self.textarea.text(),
                    self.textarea.cursor(),
                    &self.remote_servers,
                );
                if current.as_ref() == Some(argument) && argument.command.is_current() {
                    let start = argument.range.start;
                    self.textarea
                        .replace_range(argument.range.clone(), &selected.name);
                    self.textarea.set_cursor(start + selected.name.len());
                }
                return Some(InputResult::None);
            }
            return None;
        }
        if !selected.command.is_current() || !self.command_allowed(&selected.command.name) {
            self.active_popup = ActivePopup::None;
            self.report_slash_error("The selected command is no longer available.".into());
            return Some(InputResult::None);
        }
        let action = if slash {
            Completion::Insert
        } else {
            self.completion(&selected, tab)
        };
        if matches!(
            action,
            Completion::Insert | Completion::Run { complete: true }
        ) {
            self.complete_command(&selected.name, command_end(self.textarea.text()));
            self.command = Some(selected.command.clone());
        }
        Some(match action {
            Completion::Run { .. } => self.submit_key(false).0,
            Completion::Queue => self.submit_key(true).0,
            _ => InputResult::None,
        })
    }

    fn completion(&self, selected: &CommandMatch, tab: bool) -> Completion {
        let text = self.textarea.text();
        let end = command_end(text);
        let exact = text.get(1..end) == Some(&selected.name);
        let args = text[end..].trim();
        if selected.command.name == "exit" && (!exact || !args.is_empty()) {
            return Completion::Insert;
        }
        if !tab || (selected.command.name == "skills" && args.is_empty()) {
            return Completion::Run { complete: !exact };
        }
        if !exact
            || (end == text.len()
                && !selected
                    .command
                    .argument_choices(&self.remote_servers)
                    .is_empty())
        {
            Completion::Insert
        } else if self.tab_queues() {
            Completion::Queue
        } else {
            Completion::Keep
        }
    }

    pub(super) fn draft_hints(&self) -> DraftHints {
        if let Some(reason) = self.access.notice() {
            return DraftHints::Restricted(reason);
        }
        let busy = self.is_task_running || self.is_compacting;
        let tab_busy = self.tab_queues();
        let held = self.queue_on_enter.get() || self.is_compacting;
        if self.attachment_selected() {
            return DraftHints::Attachment;
        }
        match &self.active_popup {
            ActivePopup::Command(popup) => {
                if let Some(selected) = popup.selected_item() {
                    if popup.argument.is_some() {
                        return DraftHints::Popup(Some("run"), Some("complete"));
                    }
                    return DraftHints::Popup(
                        self.completion(&selected, false).label(),
                        self.completion(&selected, true).label(),
                    );
                }
            }
            ActivePopup::Mention(p) if p.selected().is_some() => {
                return DraftHints::Popup(Some("select"), Some("complete"))
            }
            ActivePopup::Skill(p) if p.selected_mention().is_some() => {
                return DraftHints::Popup(Some("select"), Some("complete"))
            }
            _ => {}
        }
        match self.input_kind() {
            crate::user_message::InputKind::Shell => {
                DraftHints::shell(tab_busy, held, self.textarea.text().trim().is_empty())
            }
            crate::user_message::InputKind::Command => DraftHints::Action("run", tab_busy),
            crate::user_message::InputKind::Message => {
                let verb = if held {
                    "queue"
                } else if busy {
                    "steer"
                } else {
                    "send"
                };
                DraftHints::Action(verb, tab_busy)
            }
        }
    }

    fn complete_command(&mut self, name: &str, end: usize) {
        let mut completion = format!("/{name}");
        let mut target = completion.len();
        if let Some(separator) = self.textarea.text()[end..].chars().next() {
            target += separator.len_utf8();
        } else {
            completion.push(' ');
            target += 1;
        }
        self.textarea.replace_range(0..end, &completion);
        self.textarea.set_cursor(target);
        self.paste_burst.clear_window_after_non_char();
    }

    pub(super) fn report_slash_error(&self, message: String) {
        self.app_event_tx.send(AppEvent::InsertHistoryCell(Box::new(
            history_cell::new_error_event(message),
        )));
    }

    pub(super) fn command_refusal(&self, command: &commands::Choice, args: &str) -> Option<String> {
        if self
            .command
            .as_ref()
            .is_some_and(|held| held.name != command.name || !held.is_current())
        {
            Some("The selected command is no longer available.".into())
        } else if self.command_scope.as_ref().is_some_and(|scope| {
            !scope.contains(&command.name.as_str()) && !command.name.contains(':')
        }) {
            Some(format!(
                "'/{name}' is unavailable here; Esc returns to the main conversation.",
                name = command.name
            ))
        } else if self.command_disabled(&command.name) {
            Some(format!(
                "'/{name}' is turned off: it failed earlier in this run.",
                name = command.name
            ))
        } else if self.access.notice().is_none()
            && (self.is_task_running || self.is_compacting || self.has_pending_input)
            && commands::find(&command.name).is_some_and(|spec| !spec.available_during_task(args))
        {
            Some(format!(
                "'/{}' is disabled while a task is in progress.",
                command.name
            ))
        } else if !self.images.is_empty() && !command.accepts_images() {
            Some(format!(
                "'/{}' does not accept images. Remove them or send a message.",
                command.name
            ))
        } else {
            None
        }
    }

    pub(super) fn reject_unrecognized_command(&mut self, name: &str) {
        let message = format!(
            r#"Unrecognized command '/{name}'. Type "/" for a list of supported commands."#
        );
        self.app_event_tx.send(AppEvent::InsertHistoryCell(Box::new(
            history_cell::new_info_event(message, None),
        )));
        self.textarea.set_cursor(self.textarea.text().len());
    }

    /// Heuristic for whether the typed slash command looks like a valid
    /// prefix for any known command.
    /// Empty names only count when there is no extra content after the '/'.
    fn looks_like_slash_prefix(&self, name: &str, rest_after_name: &str) -> bool {
        if name.is_empty() {
            return rest_after_name.is_empty();
        }
        commands::has_prefix(
            name,
            &self
                .hidden_commands()
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>(),
        )
    }

    pub(super) fn sync_command_popup(&mut self, allow: bool) {
        let text = self.textarea.text();
        let end = command_end(text);
        let cursor = self.textarea.cursor();
        let is_command = self.prefix == super::Prefix::Normal && text.starts_with('/');
        if !is_command || end <= 1 {
            self.command = None;
        } else if !self
            .command
            .as_ref()
            .is_some_and(|c| c.names().any(|n| n == &text[1..end]))
        {
            self.command = commands::choices()
                .iter()
                .find(|choice| choice.names().any(|n| n == &text[1..end]))
                .cloned();
        }
        let atomic = self.command.is_some() && end < text.len() && !(1..end).contains(&cursor);
        self.textarea.sync_command_element(atomic.then_some(end));

        let text = self.textarea.text();
        let can_show = allow && is_command && !self.history.should_handle_navigation(text, cursor);
        let argument = can_show
            .then(|| commands::argument_at(text, cursor, &self.remote_servers))
            .flatten()
            .filter(|arg| self.command_allowed(&arg.command.name));
        let token_end = argument.as_ref().map_or(end, |arg| arg.range.end);
        let dismissed = self.dismissed_command.as_deref() == Some(&text[..token_end]);
        if !dismissed {
            self.dismissed_command = None;
        }
        if !dismissed {
            if let Some(argument) = argument {
                if !matches!(&self.active_popup, ActivePopup::Command(p) if p.argument.as_ref() == Some(&argument))
                {
                    self.active_popup = ActivePopup::Command(CommandPopup::arguments(argument));
                }
                return;
            }
            if can_show && cursor <= end {
                let filter_end = if cursor <= 1 { end } else { cursor };
                let name = &text[1..filter_end];
                if self.looks_like_slash_prefix(name, &text[filter_end..]) {
                    let filter = text[..filter_end].to_owned();
                    if !matches!(&self.active_popup, ActivePopup::Command(p) if p.argument.is_none())
                    {
                        self.active_popup =
                            ActivePopup::Command(CommandPopup::new(self.hidden_commands()));
                    }
                    if let ActivePopup::Command(popup) = &mut self.active_popup {
                        popup.on_composer_text_change(filter);
                    }
                    return;
                }
            }
        }
        if matches!(self.active_popup, ActivePopup::Command(_)) {
            self.active_popup = ActivePopup::None;
        }
    }
}

fn command_end(text: &str) -> usize {
    text.find(char::is_whitespace).unwrap_or(text.len())
}

#[cfg(test)]
mod tests;
