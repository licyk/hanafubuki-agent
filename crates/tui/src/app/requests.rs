// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! What the slash commands ask of the app itself: a copy to the clipboard
//! (`/copy`, `/export`), select mode in the owned transcript, the cleared
//! screen of `/clear`, a message `/init` submits, thinking disclosure, and
//! `/resume TEXT`'s lookup (Codex's `ClearUi`, `CopySelection` and
//! `ResumeSessionByIdOrName` events).

use std::io::{self, Write};
use std::time::Instant;

use ratatui::backend::Backend;

use super::{new_view, App};
use crate::app_event::{AgentCommand, AppCommand, AppEvent, Op};
use crate::history_cell;
use crate::resume_picker::find_session_by_title;
use crate::transcript_view::TranscriptHistoryState;
use crate::tui::Tui;
use crate::user_message::UserMessage;

impl App {
    pub(super) fn run_app_command<B: Backend<Error = io::Error> + Write>(
        &mut self,
        tui: &mut Tui<B>,
        command: AppCommand,
    ) {
        match command {
            AppCommand::FollowLatest => {
                self.transcript_view.jump_to_latest();
                self.schedule_frame(Instant::now());
            }
            AppCommand::Copy(text) => {
                let _ = self.clipboard.copy(&text);
            }
            AppCommand::SelectTranscript => {
                if !self
                    .transcript_view
                    .begin_select_mode(&self.transcript_cells)
                {
                    self.add_info("Nothing to select yet");
                }
                self.schedule_frame(Instant::now());
            }
            AppCommand::ClearScreen => self.clear_screen(tui),
            AppCommand::Submit(text) => self
                .chat_widget
                .submit_user_message(UserMessage::from_text(text)),
            AppCommand::ResumeNamed(text) => self.resume_named(tui, text),
            AppCommand::Replay(text) => {
                // A preset run from the center's page runs in the
                // conversation, which the center would hide.
                self.close_settings_center(tui);
                self.chat_widget.replay_input(text)
            }
            AppCommand::SavePreferences(patch, message) => self.save(patch, message),
            AppCommand::PreferencesSaved {
                patch,
                message,
                saved,
            } => self.preferences_saved(patch, message, saved),
            AppCommand::TuiSettingsWritten {
                message,
                written,
                shadowed,
            } => self.tui_settings_written(message, written, shadowed),
            AppCommand::DismissWarning(key) => self.chat_widget.dismiss_warning(key),
            AppCommand::ToggleVim => {
                let enabled = !self.chat_widget.vim_enabled();
                self.chat_widget.set_vim_enabled(enabled);
                self.workspace.set_vim_enabled(enabled);
                self.chat_widget.add_info_message(
                    if enabled {
                        "Vim editing enabled"
                    } else {
                        "Vim editing disabled"
                    }
                    .to_string(),
                );
                self.schedule_frame(Instant::now());
            }
            AppCommand::ToggleThinking => {
                // Scrollback's view shows the tail; what was written stays.
                let cells = if self.mode.is_owned() {
                    &self.transcript_cells
                } else {
                    self.tail.cells()
                };
                if self.transcript_view.toggle_thinking(cells) {
                    self.schedule_frame(Instant::now());
                }
            }
        }
    }

    /// Clears what the session showed: the terminal's scrollback and
    /// screen, or the owned transcript.
    fn clear_screen<B: Backend<Error = io::Error> + Write>(&mut self, tui: &mut Tui<B>) {
        self.transcript_cells.clear();
        self.stream_tails.invalidate();
        self.deferred_history_lines.clear();
        self.tail.clear();
        if self.mode.is_owned() {
            self.transcript_view = new_view(self.render_mode, TranscriptHistoryState::Complete);
        } else if let Err(error) = tui.clear_scrollback() {
            self.add_info(&format!("The screen was not cleared: {error}"));
        }
        self.schedule_frame(Instant::now());
    }

    /// Resumes the session `text` names, or opens the picker searching for
    /// it.
    fn resume_named<B: Backend<Error = io::Error> + Write>(
        &mut self,
        tui: &mut Tui<B>,
        text: String,
    ) {
        let found = match text.trim().parse::<u64>() {
            Ok(number) => Ok(Some(self.bridge.display_session_id(number))),
            Err(_) => find_session_by_title(&text, |request| self.bridge.list_sessions(request)),
        };
        match found {
            Ok(Some(session_id)) => self
                .app_event_tx
                .send(AppEvent::Op(Op::Command(AgentCommand::Resume(session_id)))),
            Ok(None) => {
                let picker = self.bridge.picker(false).with_query(text);
                self.show_resume_picker(tui, picker);
            }
            Err(error) => {
                let cell = history_cell::new_error_event(format!("/resume: {error}"));
                self.app_event_tx
                    .send(AppEvent::InsertHistoryCell(Box::new(cell)));
            }
        }
    }

    fn add_info(&self, message: &str) {
        let cell = history_cell::new_info_event(message.to_string(), None);
        self.app_event_tx
            .send(AppEvent::InsertHistoryCell(Box::new(cell)));
    }
}

impl App {
    pub(super) fn handle_agent_reply<B: Backend<Error = io::Error> + Write>(
        &mut self,
        tui: &mut Tui<B>,
        reply: crate::agent_bridge::AgentReply,
    ) {
        if let Some(tasks) = self.workspace.tasks.as_mut() {
            use crate::agent_bridge::AgentReply;
            if matches!(reply, AgentReply::ConnectionLost) {
                tasks.disconnect();
            }
        }
        let connected = matches!(
            reply,
            crate::agent_bridge::AgentReply::RemoteConnected { .. }
        );
        let created = matches!(&reply, crate::agent_bridge::AgentReply::SessionCreated(..));
        let update = self.bridge.reply(reply);
        if created {
            self.chat_widget
                .bind_input_target(self.bridge.input_target());
        }
        if connected {
            if matches!(&update, Some(crate::agent_bridge::TurnUpdate::Error(_))) {
                self.show_update(crate::agent_bridge::TurnUpdate::Ended(
                    crate::agent_bridge::TurnEnd::ControlLost,
                ));
            }
            if self.resume_picker.take().is_some() {
                self.leave_alt_screen(tui);
            }
            self.maintenance.snapshot = Default::default();
            crate::commands::directory::reset_peer(true);
            crate::commands::directory::trajectory_available(self.bridge.supports_trajectory());
            // A peer's process may have started its revisions over: the next
            // notices are read again from wherever the new connection is.
            self.settings_revision = 0;
            self.interface_revision = 0;
            self.reload_server_preferences();
            self.server_interface_changed(0);
            self.bridge.refresh_extensions(self.tui_state.id);
        }
        if let Some(update) = update {
            self.show_update(update);
        }
        if connected {
            self.show_server_version();
        }
        self.queue_settings_page_check();
    }
}
