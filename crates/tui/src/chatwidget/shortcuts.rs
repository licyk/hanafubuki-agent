// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! The session's keys (Codex's `chatwidget/reasoning_shortcuts.rs` and its
//! mode cycle): Shift+Tab switches between the default and the plan mode
//! as `/mode` does, and Alt+, and Alt+. step the reasoning effort a level
//! through what `/effort` offers. Each is read while the composer has the
//! keys, where its command runs, and is refused during a task as its
//! command is.

use hanafubuki_agent_session_types::AgentSessionMode;
use ratatui::crossterm::event::KeyEvent;

use super::ChatWidget;
use crate::agent_bridge::EffortCall;
use crate::app_event::{AgentCommand, AppCommand, AppEvent, Op};
use crate::commands;
use crate::keymap::{self, Action};

impl ChatWidget {
    pub(crate) fn insert_cursor(&self) -> bool {
        if self.bottom_pane.composer_focused() {
            self.bottom_pane.composer.insert_cursor()
        } else {
            self.with_question_input(|editor| editor.insert_cursor())
                .unwrap_or(false)
        }
    }

    pub(crate) fn vim_enabled(&self) -> bool {
        self.bottom_pane.composer.vim_enabled()
    }
    pub(crate) fn set_vim_enabled(&mut self, enabled: bool) {
        self.bottom_pane.composer.set_vim_enabled(enabled);
        self.async_questions.set_vim_enabled(enabled);
        self.request_redraw();
    }

    pub(crate) fn vim_contexts(&self) -> &'static [keymap::Context] {
        if self.bottom_pane.composer_focused() {
            self.bottom_pane.composer.vim_contexts()
        } else {
            &[]
        }
    }

    pub(crate) fn vim_owns(&self, key: &KeyEvent, at: std::time::Instant) -> bool {
        self.bottom_pane.composer_focused() && self.bottom_pane.composer.vim_owns(key, at)
    }
    /// Takes `key` when it is one of the session's keys.
    pub(super) fn handle_session_key(&mut self, key: &KeyEvent) -> bool {
        if !self.bottom_pane.no_modal_or_popup_active() {
            return false;
        }
        if keymap::matches(Action::ToggleVimMode, key) {
            self.app_event_tx
                .send(AppEvent::Command(AppCommand::ToggleVim));
            return true;
        }
        if keymap::matches(Action::Copy, key) && self.bottom_pane.command_allowed("copy") {
            commands::send_session_call(
                &self.app_event_tx,
                crate::agent_bridge::SessionCall::CopyAnswer,
            );
            return true;
        }
        if keymap::matches(Action::OpenWarnings, key)
            && self.bottom_pane.command_allowed("warnings")
        {
            self.dispatch_command(&commands::WARNINGS, String::new());
            return true;
        }
        if keymap::matches(Action::ToggleRawOutput, key) && self.bottom_pane.command_allowed("raw")
        {
            self.app_event_tx.send(AppEvent::SetRawOutput(None));
            return true;
        }
        if keymap::matches(Action::ClearTerminal, key) {
            if self.bottom_pane.is_task_running() {
                self.add_error_message(
                    "Cannot clear the display while a task is in progress.".into(),
                );
            } else {
                self.app_event_tx
                    .send(AppEvent::Command(AppCommand::ClearScreen));
            }
            return true;
        }
        if keymap::matches(Action::CycleMode, key) && self.bottom_pane.command_allowed("mode") {
            self.cycle_mode();
            return true;
        }
        let raise = if keymap::matches(Action::ReasoningUp, key) {
            true
        } else if keymap::matches(Action::ReasoningDown, key) {
            false
        } else {
            return false;
        };
        if !self.bottom_pane.command_allowed("effort") {
            return false;
        }
        self.step_effort(raise);
        true
    }

    fn cycle_mode(&mut self) {
        if self.refuses_during_task(&commands::MODE, "") {
            return;
        }
        let next = match self.mode {
            AgentSessionMode::Default => AgentSessionMode::Plan,
            AgentSessionMode::Plan => AgentSessionMode::Default,
        };
        self.app_event_tx.send(AppEvent::Op(Op::EnsureSession));
        self.app_event_tx
            .send(AppEvent::Op(Op::Command(AgentCommand::SetMode(next))));
    }

    fn step_effort(&mut self, raise: bool) {
        // As `/effort`: a running turn takes the new effort at its next step.
        self.app_event_tx.send(AppEvent::Op(Op::EnsureSession));
        self.app_event_tx
            .send(AppEvent::Op(Op::Command(AgentCommand::Effort(
                EffortCall::Step { raise },
            ))));
    }
}
