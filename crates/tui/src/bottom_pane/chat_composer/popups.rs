// Modified from OpenAI Codex rust-v0.93.0 (Apache-2.0).

//! Slash command completion and delivery of asynchronous file matches.
//! Mention popup routing and completion live in the sibling mentions module.

use ratatui::crossterm::event::KeyCode;
use ratatui::crossterm::event::KeyEvent;
use ratatui::crossterm::event::KeyModifiers;

use super::ActivePopup;
use super::ChatComposer;
use super::CommandPopup;
use super::InputResult;
use crate::app_event::AppEvent;
use crate::bottom_pane::footer::reset_mode_after_activity;
use crate::commands;
use crate::commands::{parse_input, ParsedInput};
use crate::file_search::FileMatch;
use crate::history_cell;
use crate::user_message::UserMessage;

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
        !self.command_disabled(name)
            && self
                .command_scope
                .is_none_or(|scope| scope.contains(&name) || name.contains(':'))
    }

    /// Limits the commands to `scope` (`None`: every command): the popup
    /// lists only those, and typing another says it is unavailable here.
    pub(crate) fn set_command_scope(&mut self, scope: Option<&'static [&'static str]>) {
        self.command_scope = scope;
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
        if let Some(scope) = self.command_scope {
            hidden.extend(
                commands::choices()
                    .iter()
                    .map(|command| command.name.clone())
                    .filter(|name| !scope.contains(&name.as_str()) && !name.contains(':')),
            );
        }
        hidden
    }

    pub(crate) fn insert_str(&mut self, text: &str) {
        self.insert_visible(text);
        self.sync_popups();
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
    ) -> (InputResult, bool) {
        use crate::keymap::{self, Action};
        self.footer_mode = reset_mode_after_activity(self.footer_mode);
        let ActivePopup::Command(popup) = &mut self.active_popup else {
            unreachable!();
        };
        let done = (InputResult::None, true);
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
        let slash = key_event.code == KeyCode::Char('/') && key_event.modifiers.is_empty();
        if !tab && !submit && !slash {
            return self.handle_input_basic(key_event);
        }
        if key_event.kind != ratatui::crossterm::event::KeyEventKind::Press {
            return done;
        }
        let Some(selected) = popup.selected_item() else {
            return self.handle_key_event_without_popup(key_event);
        };
        if let Some(argument) = &popup.argument {
            if tab {
                let current = commands::argument_at(self.textarea.text(), self.textarea.cursor());
                if current.as_ref() == Some(argument) && argument.command.is_current() {
                    let start = argument.range.start;
                    self.textarea
                        .replace_range(argument.range.clone(), &selected.name);
                    self.textarea.set_cursor(start + selected.name.len());
                }
                return done;
            }
            return self.handle_key_event_without_popup(key_event);
        }
        if !selected.command.is_current() || !self.command_allowed(&selected.command.name) {
            self.active_popup = ActivePopup::None;
            self.report_slash_error("The selected command is no longer available.".into());
            return done;
        }
        let text = self.textarea.text();
        let end = command_end(text);
        let exact = text.get(1..end) == Some(&selected.name);
        let exit = selected.command.name == "exit";
        let skills = selected.command.name == "skills" && text[end..].trim().is_empty();
        let arguments = !selected.command.first_argument_choices().is_empty();
        if exit && (!exact || !text[end..].trim().is_empty()) {
            self.complete_command(&selected.name, end);
            return done;
        }
        if !exact || (tab && arguments && end == text.len()) || slash {
            self.complete_command(&selected.name, end);
            if !(submit || tab && skills) {
                return done;
            }
        }
        if tab && !skills && !(self.is_task_running || self.is_compacting) {
            return done;
        }
        self.submit_key(tab && !skills, std::time::Instant::now())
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

    fn report_slash_error(&self, message: String) {
        self.app_event_tx.send(AppEvent::InsertHistoryCell(Box::new(
            history_cell::new_error_event(message),
        )));
    }

    /// The command the message names, with the text after its name when
    /// it takes any (Codex's split of `/name args`); `None` when the
    /// message is no command, or text follows a command that takes none.
    /// A command turned off is not run: the transcript says so.
    pub(super) fn try_dispatch_slash_command(&mut self) -> Option<InputResult> {
        let text = self.current_text_with_pending();
        let ParsedInput::Command(command, args) = parse_input(&text) else {
            return None;
        };
        let refusal = if self.command_scope.is_some_and(|scope| {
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
        } else {
            None
        };
        if let Some(message) = refusal {
            self.report_slash_error(message);
            return Some(InputResult::None);
        }
        if command.name == "plan" && !args.is_empty() {
            let mut message = self.prepare_submission()?;
            message.keep_text(message.text.len() - args.len()..message.text.len());
            message.kind = super::InputKind::Message;
            return Some(InputResult::Plan(message));
        }
        self.textarea.set_text_clearing_elements("");
        self.history
            .record_local_submission(UserMessage::interactive(text.trim_end().into()));
        self.pending_pastes.clear();
        Some(InputResult::Command(command, args))
    }

    /// A message that starts with `/name` naming no command is not sent: the
    /// transcript says so and the text stays. A leading space, or a slash in
    /// the name (a path), sends it as it is.
    pub(super) fn reject_unrecognized_command(&mut self) -> bool {
        let text = self.textarea.text().to_string();
        let ParsedInput::Unrecognized(name) = parse_input(&text) else {
            return false;
        };
        let message = format!(
            r#"Unrecognized command '/{name}'. Type "/" for a list of supported commands."#
        );
        self.app_event_tx.send(AppEvent::InsertHistoryCell(Box::new(
            history_cell::new_info_event(message, None),
        )));
        self.textarea.set_cursor(text.len());
        true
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
        let atomic = is_command
            && end < text.len()
            && !(1..end).contains(&cursor)
            && commands::choices()
                .iter()
                .any(|choice| choice.names().any(|n| n == &text[1..end]));
        self.textarea.sync_command_element(atomic.then_some(end));

        let text = self.textarea.text();
        let can_show = allow && is_command && !self.history.should_handle_navigation(text, cursor);
        let argument = can_show
            .then(|| commands::argument_at(text, cursor))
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
