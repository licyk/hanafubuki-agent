// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! What the chat does with the messages the person sends (Codex's
//! `input_flow.rs` and `input_restore.rs`) through its queue
//! (`input_queue`): a message starts a turn, steers the running one or
//! waits; the bridge's answers move it along; a turn's end starts the next
//! one or puts the messages back in the composer; Esc and Shift+Left act
//! on what waits. A message is written into the conversation when it
//! reaches it: as it starts a turn, or once the turn read it as steering;
//! a steer's clipboard images are then removed (the session keeps its
//! copy), a turn's once the turn is accepted (`agent_bridge::start`). A
//! message with images the model is known not to read stays in the
//! composer (`images`).

use super::input_queue::{EscAction, Settled, Submission};
use super::ChatWidget;
use crate::agent_bridge::SteerOutcome;
use crate::app_event::{AppEvent, Op};
use crate::history_cell;
use crate::user_message::InputKind;
use crate::user_message::UserMessage;

const REVIEW_HOLDS_MESSAGES: &str = "Messages sent during /review wait for it to end. \
     Press Ctrl-C now to cancel the review.";

impl ChatWidget {
    pub(crate) fn modal_open(&self) -> bool {
        !self.bottom_pane.composer_focused()
    }

    pub(crate) fn dragging_input(&self) -> bool {
        self.bottom_pane.composer.dragging()
    }

    pub(crate) fn cancel_footer_press(&mut self) {
        self.footer_press.cancel();
    }

    pub(crate) fn cancel_input_drag(&mut self) {
        if !self.bottom_pane.shortcut_help_open() {
            self.cancel_footer_press();
        }
        self.bottom_pane.composer.cancel_drag();
    }

    pub(crate) fn selected_text(
        &self,
        point: Option<ratatui::layout::Position>,
    ) -> Option<std::borrow::Cow<'_, str>> {
        if let Some(text) = self.bottom_pane.selected_text(point) {
            return Some(text.into());
        }
        self.with_question_input(|draft| draft.selected_text(point).map(str::to_owned))
            .flatten()
            .map(Into::into)
    }

    pub(crate) fn clear_selection(&mut self) -> bool {
        self.bottom_pane.clear_selection()
            || self
                .with_question_input(|draft| draft.cancel_edit())
                .unwrap_or(false)
    }

    /// Enter: sends `message` to the session, created by it when there is
    /// none; with no Provider or model set up yet, the message goes back to
    /// the composer and the setup opens.
    pub(crate) fn submit_user_message(&mut self, message: UserMessage) {
        self.send_user_message(message, false);
    }

    pub(crate) fn take_startup_draft(
        &mut self,
        draft: crate::bottom_pane::StartupDraft,
        submit: bool,
    ) {
        let submit = submit
            && !self.setup_needed.provider
            && !self.session_open
            && !self.is_task_running()
            && self.no_modal_or_popup_active();
        if !self.bottom_pane.composer.is_empty() && !draft.text().0.is_empty() {
            self.add_info_message(
                "The command-line prompt is in the composer. Your separate startup draft is in this TUI's input history.".into(),
            );
        }
        if let Some(message) = draft.install(&mut self.bottom_pane.composer, submit) {
            self.queue_user_message(message);
        }
    }

    /// Tab while a turn runs: `message` waits for the turns before it.
    pub(super) fn queue_user_message(&mut self, message: impl Into<UserMessage>) {
        let message = message.into();
        if message.kind == InputKind::Command {
            self.queue_command(message);
        } else {
            self.send_user_message(message, true);
        }
    }

    pub(super) fn restore_plan_draft(&mut self, mut message: UserMessage) {
        if !message.is_empty() {
            message.kind = InputKind::Command;
            message.prepend("/plan ");
            self.bottom_pane.restore_draft(message);
        }
    }

    pub(super) fn enter_plan(&mut self, message: UserMessage) {
        if !self.session_open && (self.setup_needed.provider || self.setup_needed.model) {
            self.restore_plan_draft(message);
            self.open_setup();
            return;
        }
        self.app_event_tx.send(AppEvent::Op(Op::EnsureSession));
        self.app_event_tx.send(AppEvent::Op(Op::Command(
            crate::app_event::AgentCommand::EnterPlan(message),
        )));
    }

    pub(super) fn plan_entered(
        &mut self,
        message: crate::user_message::UserMessage,
        result: Result<(), String>,
    ) {
        if let Err(error) = result {
            self.restore_plan_draft(message);
            self.add_error_message(error);
            return;
        }
        self.mode = hanafubuki_agent_session_types::AgentSessionMode::Plan;
        self.add_info_message("Plan mode enabled".to_string());
        self.sync_status_line();
        if !message.is_empty() {
            self.send_user_message(message, true);
        }
    }

    fn queue_command(&mut self, message: UserMessage) {
        let running = self.is_task_running() || self.background_hold;
        match self.input_queue.queue(message, running) {
            Submission::Start(queued) => self.run_queued(queued),
            Submission::Steer { .. } | Submission::Waits => {}
        }
        self.sync_pending_input();
    }

    pub(super) fn send_user_message(&mut self, message: UserMessage, queue: bool) -> bool {
        if let Some(why) = self.bottom_pane.composer.access.notice() {
            self.add_error_message(why.into());
            self.bottom_pane.restore_draft(message);
            return false;
        }
        let shell = message.kind == InputKind::Shell;
        if message.is_empty() {
            return false;
        }
        // A Provider is the one absence with nothing to do here: the message
        // is kept while it is added. Without a model the message is sent as
        // it is: the Agent refuses the turn, and its own refusal is the
        // accurate account of what is missing.
        if self.setup_needed.provider && !self.session_open {
            self.bottom_pane.set_composer_message(message);
            self.add_info_message(
                "Set up a model Provider and choose a model first; your message is kept."
                    .to_string(),
            );
            self.open_setup();
            return false;
        }
        let running = self.bottom_pane.is_task_running();
        let wait = self.hold_user_input();
        let help = shell && message.command_body().trim().is_empty();
        if shell
            && (!message.images.is_empty()
                || (!queue && (help || (running && self.active_turn.is_some() && !wait))))
        {
            self.submit_shell_command(message);
            return true;
        }
        if let Some(refusal) = self.images_refusal(&message) {
            self.add_error_message(refusal);
            self.bottom_pane.restore_draft(message);
            return false;
        }
        self.session_open = true;
        let hold_for_background = queue && self.background_hold;
        if self.app_event_tx.queued.is_some() && !running && !wait && !shell && !hold_for_background
        {
            self.input_queue.starting();
            self.start_turn(message);
            return true;
        }
        let queue = queue || wait || self.commands_only();
        if !help && !self.background_hold && self.input_queue.queues_on_server(running, queue) {
            self.queue_on_server(message);
            return true;
        }
        let submission = if queue || shell {
            self.input_queue
                .queue(message, self.is_task_running() || self.background_hold)
        } else {
            self.input_queue.submit(message, running)
        };
        match submission {
            Submission::Start(queued) => self.run_queued(queued),
            Submission::Steer { id, message } => self.send_steer(id, message),
            Submission::Waits => {}
        }
        self.sync_pending_input();
        true
    }

    fn hold_user_input(&self) -> bool {
        self.input_queue.in_review() || self.plan_stream_controller.is_some() || self.compacting
    }

    pub(super) fn queue_on_enter(&self) -> bool {
        self.hold_user_input()
            || if self.bottom_pane.is_task_running() {
                if self.bottom_pane.composer.input_kind() == InputKind::Shell {
                    self.active_turn.is_none()
                } else {
                    self.input_queue.ending().is_some() || self.commands_only()
                }
            } else {
                self.has_pending_input()
            }
    }

    fn commands_only(&self) -> bool {
        if self.user_shell {
            return true;
        }
        let mut commands = self
            .running_tools
            .iter()
            .filter_map(|(id, cell)| cell.cell().active_command_user(id));
        commands.next() == Some(true) && commands.all(|by_user| by_user)
    }

    /// Runs the item the queue hands over: a turn starts with a message, a
    /// `!` command runs, and a `/` command dispatches — each once nothing
    /// else runs, which is what leaving the queue means.
    fn run_queued(&mut self, message: UserMessage) {
        if message.kind == InputKind::Command
            || message.kind == InputKind::Shell && message.command_body().trim().is_empty()
        {
            let id = self.input_queue.begin_command();
            let tx = self.app_event_tx.for_queued_command(id);
            let old = std::mem::replace(&mut self.app_event_tx, tx);
            self.dispatch_queued(message);
            self.app_event_tx = old;
        } else {
            self.dispatch_queued(message);
        }
    }

    pub(crate) fn command_settled(&mut self, id: uuid::Uuid) {
        self.input_queue.command_settled(id);
    }

    pub(crate) fn resume_after_command(&mut self) {
        if (self.no_modal_or_popup_active() || self.report_open())
            && self
                .input_queue
                .resume_after_command(self.is_task_running())
        {
            self.advance_input_queue();
        }
    }

    fn dispatch_queued(&mut self, message: UserMessage) {
        match message.kind {
            InputKind::Message => self.start_turn(message),
            InputKind::Shell => self.submit_shell_command(message),
            InputKind::Command => {
                let parsed = crate::commands::parse_input(&message.text);
                if message.command.as_ref().is_some_and(|held| {
                    !held.is_current() || !matches!(&parsed, crate::commands::ParsedInput::Command(c, _) if c.name == held.name)
                }) {
                    self.add_error_message("The selected command is no longer available.".into());
                    return;
                }
                match parsed {
                    crate::commands::ParsedInput::Command(command, args) => {
                        if !self.bottom_pane.command_allowed(&command.name) {
                            self.add_error_message(format!("'/{}' is no longer available here.", command.name));
                            return;
                        }
                        if !message.images.is_empty() && !command.accepts_images() {
                            self.add_error_message(format!("'/{}' does not accept images.", command.name));
                            self.bottom_pane.restore_draft(message);
                            return;
                        }
                        self.dispatch_choice(command, message.into_arguments(&args));
                    }
                    crate::commands::ParsedInput::Unrecognized(name) => self.add_to_history(
                        history_cell::new_info_event(
                            format!(
                                r#"Unrecognized command '/{name}'. Type "/" for a list of supported commands."#
                            ),
                            None,
                        ),
                    ),
                    // A slash in the name is a path, and a message after all.
                    crate::commands::ParsedInput::Message => {
                        self.input_queue.starting();
                        self.start_turn(UserMessage { kind: InputKind::Message, ..message });
                    }
                }
            }
        }
    }

    fn start_turn(&mut self, message: UserMessage) {
        self.welcome.dismiss();
        self.show_user_prompt(&message, true);
        self.app_event_tx.send(AppEvent::Op(Op::UserInput(message)));
    }

    fn send_steer(&self, id: u64, message: UserMessage) {
        self.app_event_tx.send(AppEvent::Op(Op::Steer {
            turn: self.active_turn,
            id,
            message,
        }));
    }

    pub(super) fn on_steered(&mut self, id: u64, outcome: SteerOutcome) {
        if let Some(message) = self.input_queue.steered(id, outcome) {
            if outcome == SteerOutcome::Unknown {
                self.unconfirmed_input(message);
            } else {
                self.write_steer(&message);
            }
        }
        self.advance_input_queue();
    }

    pub(super) fn on_steering_consumed(&mut self, through: u64) {
        for message in self.input_queue.consumed(through) {
            self.write_steer(&message);
        }
        self.sync_pending_input();
    }

    /// A steer the turn read: into the conversation, which keeps its
    /// images.
    fn write_steer(&mut self, message: &UserMessage) {
        self.show_user_prompt(message, false);
    }

    /// A message sent to start a turn met a turn the chat had not heard of
    /// (a subagent's), and did not reach it.
    pub(super) fn unconfirmed_input(&mut self, message: UserMessage) {
        self.add_error_message(
            "Could not confirm delivery. Check the conversation before resending the draft.".into(),
        );
        self.bottom_pane.restore_draft(message);
    }

    pub(super) fn on_undelivered(&mut self, message: UserMessage) {
        // A `!command` that met such a turn did not start either.
        self.user_shell = false;
        self.add_error_message(
            "The message did not reach the turn; it is back in the composer.".to_string(),
        );
        self.bottom_pane.restore_draft(message);
    }

    /// Sends the next steer, and once the ended turn has settled, starts
    /// the next turn or puts the messages back in the composer.
    pub(super) fn advance_input_queue(&mut self) {
        if self.bottom_pane.composer.access.notice().is_some() {
            self.sync_pending_input();
            return;
        }
        if let Some((id, message)) = self.input_queue.next_steer() {
            self.send_steer(id, message);
        }
        if self.background_hold
            && self.input_queue.ending() != Some(super::input_queue::Ending::Interrupted)
        {
            self.input_queue.background_waiting();
            self.sync_pending_input();
            return;
        }
        if self.is_task_running() || self.input_queue.in_review() || !self.server_prefix_settled() {
            self.sync_pending_input();
            return;
        }
        match self.input_queue.settle() {
            Some(Settled::Start(queued)) => self.run_queued(queued),
            Some(Settled::Restore(message)) => self.bottom_pane.restore_draft(message),
            None => {}
        }
        self.sync_pending_input();
    }

    /// Esc while a turn runs: `true` when it only said why the review is
    /// not cancelled; otherwise the bottom pane interrupts.
    pub(super) fn interrupt_active_turn(&mut self) -> bool {
        let Some(target) = self.active_turn else {
            return false;
        };
        self.input_queue.request_interrupt(target);
        self.submit_next_input();
        true
    }

    pub(super) fn interrupt_result(
        &mut self,
        target: hanafubuki_agent_session_types::AgentTurnAccepted,
        result: Result<(), String>,
    ) {
        if !self.input_queue.finish_interrupt(target, result.is_ok()) {
            return;
        }
        if let Err(error) = result {
            self.add_error_message(format!("The turn was not interrupted: {error}"));
            self.submit_next_input();
        }
        self.advance_input_queue();
    }

    pub(super) fn esc_handled(&mut self) -> bool {
        if self.input_queue.ignore_late_interrupt() {
            self.bottom_pane
                .update_status("Message received. Ignored one interrupt.".into(), None);
            self.transient_status = true;
            return true;
        }
        if (self.input_queue.in_review() && !self.server_inputs.is_empty())
            || self.input_queue.esc() == EscAction::WarnReview
        {
            self.add_to_history(history_cell::new_warning_event(
                REVIEW_HOLDS_MESSAGES.to_string(),
            ));
            return true;
        }
        self.interrupt_active_turn()
    }

    /// Esc with no turn running while Tab input waits on background work:
    /// puts the waiting messages back into the composer. Returns whether
    /// any message was waiting.
    pub(super) fn cancel_background_queue(&mut self) -> bool {
        if !self.background_hold {
            return false;
        }
        let returned = self.input_queue.return_queued();
        if returned.is_empty() {
            return false;
        }
        self.bottom_pane
            .restore_draft(crate::user_message::UserMessage::join(returned));
        self.sync_pending_input();
        self.request_redraw();
        true
    }

    /// Shift+Left: the last message no turn has been sent back in the
    /// composer, before the draft; `false` with none waiting.
    pub(super) fn edit_queued_message(&mut self) -> bool {
        let message = if let Some(local) = self.input_queue.pop_queued() {
            local
        } else if self.recall_server_input() {
            return true;
        } else if let Some(steer) = self.input_queue.pop_editable() {
            steer
        } else {
            return false;
        };
        self.show_edited_input(None, message);
        self.sync_pending_input();
        true
    }

    /// Whether a message waits or is about to start a turn.
    pub(crate) fn has_pending_input(&self) -> bool {
        !self.server_inputs.is_empty() || self.input_queue.is_busy()
    }

    #[cfg(test)]
    pub(crate) fn composer_text(&self) -> String {
        self.bottom_pane.composer_text()
    }

    pub(crate) fn finish_steer_hint_draw(&mut self) {
        let visible = self.bottom_pane.take_steer_hint_draw();
        self.input_queue.finish_steer_hint_draw(visible);
    }

    pub(super) fn sync_pending_input(&mut self) {
        let mut preview = self.input_queue.preview();
        self.server_queue_preview(&mut preview);
        preview.questions = self.async_questions.summary();
        preview.question_deadline = self.async_questions.deadline();
        if self.bottom_pane.set_pending_input(preview) {
            self.footer_press.cancel();
        }
    }
}

impl ChatWidget {
    /// Shows a user prompt in the conversation and remembers it, so a
    /// prompt read back from the server's transcript is not shown twice.
    pub(super) fn show_user_prompt(&mut self, message: &UserMessage, starts_turn: bool) {
        self.input_queue.shown_prompts.push(message.text.clone());
        self.add_to_history(if starts_turn {
            history_cell::new_user_prompt(message)
        } else {
            history_cell::new_steering_prompt(message)
        });
    }

    /// The user prompts of the session's latest transcript page: another
    /// TUI started a turn this one did not submit. A prompt shown already
    /// is skipped; the rest are added in order, oldest first.
    pub(super) fn on_user_prompts(
        &mut self,
        prompts: Vec<hanafubuki_agent_client_types::AgentTranscriptEntry>,
    ) {
        for item in prompts.into_iter().rev() {
            let hanafubuki_agent_client_types::AgentTranscriptEntry::User {
                text,
                images,
                starts_turn,
            } = item
            else {
                continue;
            };
            if self.input_queue.shown_prompts.contains(&text) {
                continue;
            }
            let rows = crate::user_message::image_rows(images.iter().map(String::as_str));
            self.input_queue.shown_prompts.push(text.clone());
            self.add_to_history(if starts_turn {
                history_cell::user_prompt(text, rows)
            } else {
                history_cell::steering_prompt(text, rows)
            });
        }
        self.request_redraw();
    }
}
