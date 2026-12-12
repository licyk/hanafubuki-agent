// Modified from OpenAI Codex rust-v0.93.0 (Apache-2.0).

//! The slash-command popup: the commands filtered by what follows the
//! slash, those turned off left out. Codex's custom prompts and
//! feature-gated commands are not ported.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::widgets::Widget;

use super::popup_consts::MAX_POPUP_ROWS;
use super::scroll_state::ScrollState;
use super::selection_popup_common::render_rows;
use super::selection_popup_common::GenericDisplayRow;
use crate::commands::Choice;
use crate::render::Insets;
use crate::render::RectExt;
use std::sync::Arc;

/// A row of the popup: a command under one of its names. The unfiltered
/// list shows each command once, by its name; its aliases show once typed.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CommandMatch {
    pub(crate) command: Arc<Choice>,
    pub(crate) name: String,
}

pub(crate) struct CommandPopup {
    command_filter: String,
    pub(crate) argument: Option<crate::commands::Argument>,
    entries: Arc<Vec<Arc<Choice>>>,
    state: ScrollState,
    /// The commands turned off, left out.
    disabled: Vec<String>,
}

impl CommandPopup {
    pub(crate) fn pointer_key(
        &mut self,
        mouse: ratatui::crossterm::event::MouseEvent,
    ) -> Option<ratatui::crossterm::event::KeyCode> {
        self.state.pointer(
            mouse,
            if self.argument.is_some() {
                ratatui::crossterm::event::KeyCode::Tab
            } else {
                ratatui::crossterm::event::KeyCode::Enter
            },
        )
    }
    pub(crate) fn new(disabled: Vec<String>) -> Self {
        Self {
            command_filter: String::new(),
            argument: None,
            entries: crate::commands::directory::menu_choices(),
            state: ScrollState::new(),
            disabled,
        }
    }

    /// Update the filter string based on the current composer text. The text
    /// passed in is expected to start with a leading '/'. Everything after the
    /// *first* '/' on the *first* line becomes the active filter that is used
    /// to narrow down the list of available commands.
    pub(crate) fn on_composer_text_change(&mut self, text: String) {
        let first_line = text.lines().next().unwrap_or("");

        if let Some(stripped) = first_line.strip_prefix('/') {
            // Extract the *first* token (sequence of non-whitespace
            // characters) after the slash so that `/clear something` still
            // shows the help for `/clear`.
            let token = stripped.trim_start();
            let cmd_token = token.split_whitespace().next().unwrap_or("");
            self.command_filter = cmd_token.to_string();
        } else {
            // The composer no longer starts with '/'. Reset the filter so the
            // popup shows the *full* command list if it is still displayed
            // for some reason.
            self.command_filter.clear();
        }

        // Reset or clamp selected index based on new filtered list.
        let matches_len = self.filtered_items().len();
        self.state.clamp_selection(matches_len);
        self.state
            .ensure_visible(matches_len, MAX_POPUP_ROWS.min(matches_len));
    }

    /// Determine the preferred height of the popup for a given width.
    /// Accounts for wrapped descriptions so that long tooltips don't overflow.
    pub(crate) fn arguments(argument: crate::commands::Argument) -> Self {
        let mut popup = Self::new(Vec::new());
        popup.argument = Some(argument);
        popup.on_composer_text_change(String::new());
        popup
    }

    pub(crate) fn calculate_required_height(&self, width: u16) -> u16 {
        use super::selection_popup_common::measure_rows_height;
        let rows = self.rows_from_matches(self.filtered());

        1 + measure_rows_height(&rows, &self.state, MAX_POPUP_ROWS, width)
    }

    /// Compute exact/prefix matches over the commands' names, paired with
    /// optional highlight indices. Preserves the presentation order.
    fn filtered(&self) -> Vec<(CommandMatch, Option<Vec<usize>>)> {
        if let Some(arg) = &self.argument {
            return arg
                .command
                .first_argument_choices()
                .iter()
                .filter(|value| value.starts_with(&arg.word))
                .map(|value| {
                    (
                        CommandMatch {
                            name: value.to_string(),
                            command: arg.command.clone(),
                        },
                        Some((0..arg.word.chars().count()).collect()),
                    )
                })
                .collect();
        }
        let commands = &self.entries;
        let enabled = commands
            .iter()
            .filter(|command| !self.disabled.contains(&command.name));
        let filter = self.command_filter.trim();
        if filter.is_empty() {
            return enabled
                .map(|command| {
                    let name = command.name.clone();
                    (
                        CommandMatch {
                            command: command.clone(),
                            name: name.to_string(),
                        },
                        None,
                    )
                })
                .collect();
        }

        let filter_lower = filter.to_lowercase();
        let filter_chars = filter.chars().count();
        let mut exact = Vec::new();
        let mut prefix = Vec::new();
        for command in enabled {
            for name in command.names() {
                let display_lower = name.to_lowercase();
                let indices = Some((0..filter_chars).collect());
                if display_lower == filter_lower {
                    exact.push((
                        CommandMatch {
                            command: command.clone(),
                            name: name.to_string(),
                        },
                        indices,
                    ));
                } else if display_lower.starts_with(&filter_lower) {
                    prefix.push((
                        CommandMatch {
                            command: command.clone(),
                            name: name.to_string(),
                        },
                        indices,
                    ));
                }
            }
        }
        exact.extend(prefix);
        exact
    }

    fn filtered_items(&self) -> Vec<CommandMatch> {
        self.filtered().into_iter().map(|(c, _)| c).collect()
    }

    fn rows_from_matches(
        &self,
        matches: Vec<(CommandMatch, Option<Vec<usize>>)>,
    ) -> Vec<GenericDisplayRow> {
        matches
            .into_iter()
            .map(|(matched, indices)| GenericDisplayRow {
                name: if self.argument.is_some() {
                    matched.name
                } else {
                    format!("/{}", matched.name)
                },
                match_indices: indices.map(|v| {
                    v.into_iter()
                        .map(|i| i + usize::from(self.argument.is_none()))
                        .collect()
                }),
                display_shortcut: None,
                description: self
                    .argument
                    .is_none()
                    .then(|| matched.command.description.clone()),
                wrap_indent: None,
                is_disabled: false,
                disabled_reason: None,
                facts: None,
            })
            .collect()
    }

    /// Move the selection cursor one step up.
    pub(crate) fn move_up(&mut self) {
        let len = self.filtered_items().len();
        self.state.move_up_wrap(len);
        self.state.ensure_visible(len, MAX_POPUP_ROWS.min(len));
    }

    /// Move the selection cursor one step down.
    pub(crate) fn move_down(&mut self) {
        let matches_len = self.filtered_items().len();
        self.state.move_down_wrap(matches_len);
        self.state
            .ensure_visible(matches_len, MAX_POPUP_ROWS.min(matches_len));
    }

    pub(super) fn restore_selection(&mut self, selected: CommandMatch) {
        let matches = self.filtered_items();
        if let Some(at) = matches.iter().position(|entry| *entry == selected) {
            self.state.selected_idx = Some(at);
            self.state
                .ensure_visible(matches.len(), MAX_POPUP_ROWS.min(matches.len()));
        }
    }

    /// Return currently selected command, if any.
    pub(crate) fn selected_item(&self) -> Option<CommandMatch> {
        let matches = self.filtered_items();
        self.state
            .selected_idx
            .and_then(|idx| matches.get(idx).cloned())
    }
}

impl Widget for &CommandPopup {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let rows = self.rows_from_matches(self.filtered());
        let [rows_area, footer] = ratatui::layout::Layout::vertical([
            ratatui::layout::Constraint::Fill(1),
            ratatui::layout::Constraint::Length(1),
        ])
        .areas(area);
        ratatui::text::Line::from(format!("  {}", self.state.position(rows.len())))
            .render(footer, buf);
        render_rows(
            rows_area.inset(Insets::tlbr(0, 2, 0, 0)),
            buf,
            &rows,
            &self.state,
            MAX_POPUP_ROWS,
            "no matches",
        );
    }
}

#[cfg(test)]
mod tests;
