// Modified from OpenAI Codex rust-v0.93.0 (Apache-2.0).

//! What the chat does with each update of the turn: Codex's
//! `dispatch_event_msg` and its `on_*` handlers, over [`TurnUpdate`].

use std::sync::Arc;

use hanafubuki_agent_session_types::{AgentReasoningId, AgentToolCallDisplay};

use super::input_queue::Ending;
use super::ChatWidget;
use crate::agent_bridge::{TurnEnd, TurnUpdate, Warning, WarningSource};
use crate::app_event::{AgentCommand, AppEvent, Op};
use crate::history_cell::{self, LiveCell, ThinkingCell, ToolCallCell};
use crate::status_indicator_widget::StatusIndicatorWidget;
use hanafubuki_agent_session_types::AgentSessionMode;

const WORKING: &str = "Working";
const APPLY_PATCH: &str = "apply_patch";

impl ChatWidget {
    pub(crate) fn handle_turn_update(&mut self, update: TurnUpdate) {
        let Some(update) = self.handle_command_update(update) else {
            self.request_redraw();
            return;
        };
        // An entry goes in its place at once, after the message so far, whose
        // lines still to be committed are committed first.
        if self.stream_controller.is_some() && adds_entry(&update) {
            self.finish_message();
        }
        match update {
            TurnUpdate::RestoreElapsed(started) => self.bottom_pane.restore_elapsed(started),
            TurnUpdate::QueuedTurnStarted(row) => self.queued_turn_started(row),
            TurnUpdate::Admitted(turn) => {
                if self.active_turn != Some(turn) {
                    self.active_turn = Some(turn);
                    self.on_task_started();
                }
            }
            TurnUpdate::ShellRefused(message, reason) => {
                self.bottom_pane.restore_draft(message);
                self.add_error_message(format!("{reason} The command is back in the composer."));
            }
            TurnUpdate::InputProgress(row) => self.apply_input_receipts(vec![row]),
            TurnUpdate::InputReleased(id, result) => self.released_input(id, result),
            TurnUpdate::InterruptResult(target, result) => self.interrupt_result(target, result),
            TurnUpdate::ServerInputs(rows) => self.server_receipts(rows),
            TurnUpdate::InputRecalled(id,message) => self.recalled_input(id,message),
            TurnUpdate::InputError(id,error,confirmed_absent) => self.input_error(id,error,confirmed_absent),
            TurnUpdate::Started => self.on_task_started(),
            TurnUpdate::ReasoningStarted(reasoning_id) => self.on_reasoning_started(reasoning_id),
            TurnUpdate::ReasoningDelta {
                reasoning_id,
                delta,
            } => {
                if let Some((_, cell)) = self
                    .live_thinking
                    .iter()
                    .find(|(id, _)| *id == reasoning_id)
                {
                    cell.update(|cell| cell.push(&delta));
                }
            }
            TurnUpdate::ReasoningCompleted {
                reasoning_id,
                duration_millis,
            } => self.on_reasoning_completed(reasoning_id, duration_millis),
            TurnUpdate::Reasoning(reasoning) => self.bottom_pane.update_reasoning(&reasoning),
            TurnUpdate::MessageDelta(id, delta) => self.on_message_delta(id, delta),
            TurnUpdate::MessageCompleted(id) => {
                if self.assistant_message == Some(id) {
                    self.finish_message();
                }
            }
            TurnUpdate::CompletedAnswer(id, timing) => {
                if let Some(turn) = &self.turn_tools {
                    turn.set_timing(self.live_turn_timing(timing));
                    self.pending_completed_answer = Some(id);
                }
                let offer = self.completed_plan.take() == Some(id)
                    && self.mode == AgentSessionMode::Plan
                    && !self.has_pending_input()
                    && self.no_modal_or_popup_active();
                self.on_turn_ended(TurnEnd::Completed);
                if offer {
                    self.app_event_tx.send(AppEvent::Op(Op::Command(AgentCommand::ShowPlan(id))));
                }
            }
            TurnUpdate::PlanDelta(id, delta) => self.on_plan_delta(id, delta),
            TurnUpdate::PlanCompleted(id) => {
                self.completed_plan = Some(id);
                self.finish_plan();
            }
            TurnUpdate::PlanOffer(request, usage) => {
                if !self.has_pending_input() && !self.is_task_running() && self.no_modal_or_popup_active() {
                    self.run_command(&crate::commands::PLAN, |context| crate::commands::offer_plan(context, request, usage));
                }
            }
            TurnUpdate::PlanEntered(message, result) => self.plan_entered(message, result),
            TurnUpdate::PatchPreview { call_id, preview } => self.on_patch_preview(call_id, preview),
            TurnUpdate::ToolStarted {
                user_shell,
                call_id,
                name,
                subject, group,
            } => self.on_tool_started(call_id, name, subject, user_shell, group),
            TurnUpdate::ToolExecutionFinished { call_id, is_error } => {
                if let Some((_, cell)) = self.running_tools.iter().find(|(id, _)| *id == call_id) {
                    cell.update(|call| call.complete(&call_id, is_error));
                }
            }
            TurnUpdate::ToolCompleted { call_id, is_error } => {
                self.on_tool_completed(call_id, is_error)
            }
            TurnUpdate::ToolDisplayed { call_id, display } => {
                self.on_tool_displayed(&call_id, display)
            }
            TurnUpdate::CommandScript(_, call_id, script) => {
                if let Some((_, cell)) = self.running_tools.iter().chain(&self.executing_tools)
                    .chain(&self.awaiting_display).find(|(id, _)| *id == call_id) {
                    cell.update(|cell| cell.set_command_script(&call_id, script));
                    self.request_redraw();
                }
            }
            TurnUpdate::ToolOutput {
                call_id,
                text,
                truncated,
            } => self.on_tool_output(&call_id, &text, truncated),
            TurnUpdate::ToolExecution { call_id, status, exit_code } => {
                self.on_tool_execution(&call_id, status, exit_code)
            }
            TurnUpdate::ApprovalRequested(request) => {
                self.bottom_pane.push_approval_request(request)
            }
            TurnUpdate::ApprovalResolved(request_id) => {
                self.bottom_pane.dismiss_approval(request_id)
            }
            TurnUpdate::AsyncQuestions(call, questions) => self.receive_async_questions(call, questions),
            TurnUpdate::UserInputRequested(request) => {
                self.bottom_pane.push_user_input_request(request)
            }
            TurnUpdate::UserInputResolved(request_id) => {
                self.bottom_pane.dismiss_user_input(request_id)
            }
            TurnUpdate::Steered { id, outcome } => self.on_steered(id, outcome),
            TurnUpdate::SteeringConsumed(through, answered) => {
                self.resolve_async_questions(&answered);
                self.on_steering_consumed(through);
            }
            TurnUpdate::UnconfirmedSteer(message) => self.unconfirmed_steer(message),
            TurnUpdate::Undelivered(text) => self.on_undelivered(text),
            TurnUpdate::Retry(header) => {
                self.transient_status = true;
                self.bottom_pane.update_status(header, None);
            }
            TurnUpdate::Work(work) => self.on_work(work),
            TurnUpdate::CompactionRequested => self.set_compacting(true),
            TurnUpdate::CompactionRefused(error) => {
                self.add_error_message(format!("the conversation was not compacted. {error}"));
                self.set_compacting(false);
            }
            TurnUpdate::CompressionFailed(message) => {
                let warning = format!(
                    "Context compression failed; this turn goes on with the full history: {message}"
                );
                self.add_turn_note(history_cell::new_warning_event(warning.clone()));
                self.warnings
                    .push(Warning::new(WarningSource::Panics, warning));
            }
            TurnUpdate::ContextWindowLearned(tokens) => {
                self.add_turn_note(history_cell::new_info_event(
                    format!("The Provider refused the request as too long; this model's window is taken as {tokens} from now on."),
                    None,
                ))
            }
            TurnUpdate::Ended(end) => self.on_turn_ended(end),
            TurnUpdate::Error(message) => {
                self.add_turn_note(history_cell::new_error_event(message))
            }
            TurnUpdate::Notice(message) => {
                self.add_turn_note(history_cell::new_info_event(message, None))
            }
            TurnUpdate::BackgroundUpdates(summaries) => {
                self.add_turn_note(history_cell::new_background_updates(summaries))
            }
            // The commands' updates are handled before.
            TurnUpdate::SessionOpened(_)
            | TurnUpdate::Diff(_)
            | TurnUpdate::ModelList(_)
            | TurnUpdate::ModelChanged(_)
            | TurnUpdate::EffortChoices(_)
            | TurnUpdate::EffortChanged(_)
            | TurnUpdate::EffortUnchanged(_)
            | TurnUpdate::LearnedModelFactsForgotten { .. }
            | TurnUpdate::RoleChoices(_)
            | TurnUpdate::RoleChanged(_)
            | TurnUpdate::ModeChanged(_)
            | TurnUpdate::StatusReport(..)
            | TurnUpdate::ContextReport(..)
            | TurnUpdate::ProviderModels(_)
            | TurnUpdate::Mcp(_)
            | TurnUpdate::Mentions{..}
            | TurnUpdate::MentionTasks { .. }
            | TurnUpdate::Skills(_)
            | TurnUpdate::Session(_)
            | TurnUpdate::RenameFailed {..}
            | TurnUpdate::Review(_)
            | TurnUpdate::Goal(_)
            | TurnUpdate::Hooks(_)
            | TurnUpdate::Plugins(_)
            | TurnUpdate::Settings(_)
            | TurnUpdate::Subagents(_) => {}
            TurnUpdate::SessionStatus(_) => {}
        }
        self.fold_completed_turn_if_settled();
    }

    fn live_turn_timing(
        &self,
        mut timing: hanafubuki_agent_session_types::AgentTurnTiming,
    ) -> hanafubuki_agent_session_types::AgentTurnTiming {
        if let Some(status) = self.bottom_pane.status_widget() {
            timing
                .turn_working_millis
                .get_or_insert_with(|| status.elapsed_seconds() * 1000);
            // A server timestamp identifies a complete measurement, including zero thinking time.
            if timing.turn_completed_at_millis.is_none() && timing.turn_thought_millis.is_none() {
                timing.turn_thought_millis = status
                    .thinking_duration()
                    .and_then(|d| d.as_millis().try_into().ok());
            }
        }
        timing
            .turn_completed_at_millis
            .get_or_insert_with(|| chrono::Local::now().timestamp_millis() as u64);
        timing
    }

    pub(super) fn turn_details(&mut self) -> Arc<history_cell::TurnTools> {
        let turn = self
            .turn_tools
            .get_or_insert_with(|| history_cell::TurnTools::new(self.fold_enabled.clone()))
            .clone();
        if let Some(marker) = turn.marker() {
            self.add_to_history(marker);
        }
        turn
    }

    pub(crate) fn collecting_turn_details(&self) -> Option<&Arc<history_cell::TurnTools>> {
        self.turn_tools.as_ref().filter(|_| {
            self.preferences.collapse_turn_details
                && (self.is_task_running() || self.pending_completed_answer.is_some())
        })
    }

    pub(super) fn fold_completed_turn_if_settled(&mut self) {
        let Some(answer) = self.pending_completed_answer else {
            return;
        };
        if let Some(turn) = &self.turn_tools {
            if !self.running_tools.is_empty()
                || self.executing_tools.iter().any(|(_, cell)| {
                    cell.cell()
                        .turn
                        .as_ref()
                        .is_some_and(|owner| Arc::ptr_eq(owner, turn))
                })
                || self.bottom_pane.has_blocking_request()
                || self.async_questions.summary() != 0
            {
                return;
            }
            turn.finish(answer);
            self.request_redraw();
        }
        self.pending_completed_answer = None;
    }

    fn queued_turn_started(&mut self, row: hanafubuki_agent_client_types::AgentInputReceipt) {
        if let hanafubuki_agent_client_types::AgentInputState::Started { turn } = row.state {
            self.active_turn = Some(turn);
            self.user_shell = row.draft.as_ref().is_some_and(|draft| draft.shell);
        }
        self.on_task_started();
        self.apply_input_receipts(vec![row]);
    }

    fn plan_entered(
        &mut self,
        message: crate::user_message::UserMessage,
        result: Result<(), String>,
    ) {
        if let Err(error) = result {
            self.restore_plan_draft(message);
            self.add_error_message(error);
            return;
        }
        self.mode = AgentSessionMode::Plan;
        if !message.is_empty() {
            self.send_user_message(message, true);
        }
    }

    pub(super) fn on_task_started(&mut self) {
        self.completed_plan = None;
        self.turn_tools = None;
        self.pending_completed_answer = None;
        self.assistant_message = None;
        self.welcome.dismiss();
        self.bottom_pane.clear_quit_shortcut_hint();
        self.quit_shortcut_expires_at = None;
        self.quit_shortcut_key = None;
        self.bottom_pane.set_task_running(true);
        self.bottom_pane.set_interrupt_hint_visible(true);
        self.transient_status = false;
        self.had_work_activity = false;
        self.finish_plan();
        self.bottom_pane.update_status(WORKING.to_string(), None);
        self.input_queue.turn_started();
        if self.active_turn.is_some() {
            while let Some(message) = self.input_queue.pop_for_server() {
                self.queue_on_server(message);
            }
        }
    }

    fn on_reasoning_started(&mut self, reasoning_id: AgentReasoningId) {
        self.restore_working_status();
        let mut thinking = ThinkingCell::live(reasoning_id);
        thinking.turn = Some(self.turn_details().entry());
        let cell = LiveCell::new(thinking);
        self.insert_live_entry(cell.clone());
        self.live_thinking.push((reasoning_id, cell));
    }

    fn on_reasoning_completed(&mut self, reasoning_id: AgentReasoningId, duration_millis: u64) {
        let Some(index) = self
            .live_thinking
            .iter()
            .position(|(id, _)| *id == reasoning_id)
        else {
            return;
        };
        let (_, cell) = self.live_thinking.remove(index);
        cell.update(|cell| cell.complete(Some(duration_millis)));
        self.complete_live_entry(cell);
    }

    /// The patch still being written shows as its own entry, so the status
    /// line keeps saying **Working**: one update replaces the entry in
    /// place, and the call that starts takes the entry over, which is then
    /// the call's own (`PatchPreviewCell::take_over`) rather than a second
    /// entry beside it.
    fn on_patch_preview(
        &mut self,
        call_id: String,
        preview: hanafubuki_agent_contracts::AgentPatchPreview,
    ) {
        if let Some((id, cell)) = &self.live_patch_preview {
            if id == &call_id {
                let cell = cell.clone();
                cell.update(|cell| cell.update(preview));
                self.request_redraw();
                return;
            }
        }
        // A preview of another call gives way to this one: the entry it
        // stood in stays as it last stood, done.
        self.finish_patch_preview();
        if preview.files.is_empty() {
            return;
        }
        let cell = LiveCell::new(history_cell::PatchPreviewCell::new(
            call_id.clone(),
            preview,
            self.turn_details().entry(),
        ));
        self.insert_live_entry(cell.clone());
        self.live_patch_preview = Some((call_id, cell));
    }

    /// The turn ended, or another preview came first: a preview no call took
    /// over stays as it last stood, done.
    fn finish_patch_preview(&mut self) {
        if let Some((_, cell)) = self.live_patch_preview.take() {
            cell.update(|cell| cell.finish());
            self.complete_live_entry(cell);
        }
    }

    /// Consecutive calls of the same group share an entry.
    pub(super) fn on_tool_started(
        &mut self,
        call_id: String,
        name: String,
        subject: Option<String>,
        user_shell: bool,
        group: Option<hanafubuki_agent_contracts::extensions::ToolGroupHint>,
    ) {
        self.had_work_activity = true;
        if self
            .running_tools
            .iter()
            .chain(&self.awaiting_display)
            .any(|(id, _)| id == &call_id)
        {
            return;
        }
        // The call a preview was of takes the preview's entry over: one
        // entry that was the patch being written and is the call from then
        // on, never a `Previewing` header left standing above it.
        let taken = (name == APPLY_PATCH)
            .then(|| self.live_patch_preview.take())
            .flatten();
        self.restore_working_status();

        let mut call = history_cell::new_tool_call(call_id.clone(), name.clone(), subject)
            .with_group_hint(group)
            .with_grouping(self.preferences.group_tool_calls);
        if user_shell {
            call = call.typed_by_user();
        }
        if !user_shell || !self.user_shell {
            call.turn = Some(match &taken {
                Some((_, preview)) => preview.cell().turn.clone(),
                None => self.turn_details().entry(),
            });
        }
        let group = call.group();
        if let Some((_, entry)) = taken {
            let cell = LiveCell::new(call);
            entry.update(|preview| preview.take_over(cell.clone()));
            self.running_tools.push((call_id, cell));
            self.request_redraw();
            return;
        }
        if let Some(run) = self
            .tool_group
            .clone()
            .filter(|run| group.is_some() && run.cell().group() == group)
        {
            run.update(|cell| cell.join(call));
            self.running_tools.push((call_id, run));
            return;
        }
        let cell = LiveCell::new(call);
        self.insert_live_entry(cell.clone());
        if group.is_some() {
            self.tool_group = Some(cell.clone());
        }
        self.running_tools.push((call_id, cell));
    }

    /// What a running call's process printed goes to its entry, drawn at
    /// the next frame, including after the call yielded a background process.
    fn on_tool_output(&mut self, call_id: &str, text: &str, truncated: bool) {
        if let Some((_, cell)) = self
            .running_tools
            .iter()
            .chain(&self.executing_tools)
            .find(|(id, _)| id == call_id)
        {
            cell.update(|cell| cell.push_output(call_id, text, truncated));
            self.request_redraw();
        }
    }

    fn on_tool_execution(
        &mut self,
        call_id: &str,
        status: hanafubuki_agent_session_types::AgentExecutionProgressStatus,
        exit_code: Option<i32>,
    ) {
        let cell = self
            .executing_tools
            .iter()
            .chain(&self.running_tools)
            .chain(&self.awaiting_display)
            .find(|(id, _)| id == call_id)
            .map(|(_, cell)| cell.clone());
        let Some(cell) = cell else { return };
        cell.update(|cell| cell.execution_status(call_id, status, exit_code));
        self.track_execution(call_id, cell);
        self.request_redraw();
    }

    /// The call keeps its place and shape, marked finished, until what it
    /// shows arrives.
    fn on_tool_completed(&mut self, call_id: String, is_error: bool) {
        if self.awaiting_display.iter().any(|(id, _)| id == &call_id) {
            return;
        }
        let index = self.running_tools.iter().position(|(id, _)| *id == call_id);
        let cell = match index {
            Some(index) => self.running_tools.remove(index).1,
            None => {
                let mut call =
                    history_cell::new_tool_call(call_id.clone(), "tool".to_owned(), None);
                call.turn = self.work_turn();
                let cell = LiveCell::new(call);
                self.insert_live_entry(cell.clone());
                cell
            }
        };

        cell.update(|cell| cell.complete(&call_id, is_error));
        self.awaiting_display.push((call_id, cell));
    }

    /// What a finished call shows is its last revision.
    fn on_tool_displayed(&mut self, call_id: &str, display: Option<AgentToolCallDisplay>) {
        let index = self
            .awaiting_display
            .iter()
            .position(|(id, _)| id == call_id);
        let Some(index) = index else {
            return;
        };
        let (_, cell) = self.awaiting_display.remove(index);
        let display = display.unwrap_or(AgentToolCallDisplay {
            group: None,
            subject: None,
            display: None,
        });
        cell.update(|cell| cell.show(call_id, display));
        self.track_execution(call_id, cell);
    }

    fn track_execution(&mut self, call_id: &str, cell: Arc<LiveCell<ToolCallCell>>) {
        if !cell.cell().call_running(call_id) {
            self.executing_tools.retain(|(id, _)| id != call_id);
            self.complete_settled_tool(cell);
        } else if !self.executing_tools.iter().any(|(id, _)| id == call_id) {
            self.executing_tools.push((call_id.to_string(), cell));
        }
    }

    /// No further call joins this group.
    pub(super) fn close_tool_group(&mut self) {
        if let Some(run) = self.tool_group.take() {
            self.complete_settled_tool(run);
        }
    }

    /// A tool entry no call runs or waits in, and no call may join, is
    /// complete: Scrollback's tail may write it from then on.
    fn complete_settled_tool(&self, cell: Arc<LiveCell<ToolCallCell>>) {
        let same = |other: &Arc<LiveCell<ToolCallCell>>| Arc::ptr_eq(other, &cell);
        let unsettled = self.tool_group.as_ref().is_some_and(same)
            || self.running_tools.iter().any(|(_, other)| same(other))
            || self.executing_tools.iter().any(|(_, other)| same(other))
            || self.awaiting_display.iter().any(|(_, other)| same(other));
        if !unsettled {
            self.complete_live_entry(cell);
        }
    }

    fn on_turn_ended(&mut self, end: TurnEnd) {
        self.active_turn = None;
        self.finish_message();
        self.finish_patch_preview();
        // A turn that failed mid-stream sends no completion: its thinking
        // ends with the time so far.
        for (_, cell) in std::mem::take(&mut self.live_thinking) {
            cell.update(|cell| cell.complete(None));
            self.complete_live_entry(cell);
        }
        self.finish_plan();
        // A call the turn's end overtook is written as it stood.
        let mut ended: Vec<Arc<LiveCell<ToolCallCell>>> =
            self.tool_group.take().into_iter().collect();
        let mut calls = std::mem::take(&mut self.running_tools);
        if matches!(end, TurnEnd::Disconnected) {
            calls.append(&mut self.executing_tools);
            calls.append(&mut self.awaiting_display);
        }
        for (_, cell) in calls {
            if !ended.iter().any(|other| Arc::ptr_eq(other, &cell)) {
                ended.push(cell);
            }
        }
        for cell in ended {
            if matches!(end, TurnEnd::Disconnected) {
                cell.update(ToolCallCell::detach);
            } else {
                cell.update(ToolCallCell::end_running);
            }
            self.complete_settled_tool(cell);
        }
        // A message may be progress text, or a final answer followed by a
        // continuation hook. Only the turn's end confirms the work is done.
        if matches!(&end, TurnEnd::Completed) && self.had_work_activity && !self.user_shell {
            let status = self.bottom_pane.status_widget();
            self.add_to_history(history_cell::TurnCompletionSummary::new(
                status.map(StatusIndicatorWidget::elapsed_seconds),
                status.and_then(StatusIndicatorWidget::thinking_duration),
                self.turn_tools.clone(),
            ));
        }
        self.finish_async_questions();
        self.bottom_pane.dismiss_all_requests();
        self.bottom_pane.set_task_running(false);
        self.transient_status = false;
        self.had_work_activity = false;
        let user_shell = std::mem::take(&mut self.user_shell);
        let ending = match end {
            TurnEnd::Completed => Ending::Finished,
            // Losing the stream says nothing about the outcome on the server.
            TurnEnd::Disconnected => {
                self.input_queue.disconnected();
                Ending::Interrupted
            }
            // The command's entry shows it was stopped; there is no model
            // to tell.
            TurnEnd::Interrupted if user_shell => Ending::Interrupted,
            TurnEnd::Interrupted if self.input_queue.sends_steers_after_interrupt() => {
                self.add_info_message(
                    "Model interrupted to submit steer instructions.".to_string(),
                );
                Ending::Interrupted
            }
            TurnEnd::Interrupted => {
                self.add_to_history(history_cell::new_error_event(
                    "Conversation interrupted - tell the model what to do differently.".to_string(),
                ));
                Ending::Interrupted
            }
            TurnEnd::NotStarted { error, draft } => {
                self.add_error_message(error);
                self.input_queue.turn_ended(Ending::Interrupted);
                self.advance_input_queue();
                self.bottom_pane.restore_draft(draft);
                return;
            }
            TurnEnd::Failed(message) => {
                self.add_to_history(history_cell::new_error_event(message));
                Ending::Finished
            }
        };
        self.input_queue.turn_ended(ending);
        self.advance_input_queue();
    }

    pub(super) fn restore_working_status(&mut self) {
        if std::mem::take(&mut self.transient_status) {
            self.bottom_pane.update_status(WORKING.to_string(), None);
        }
    }
}

/// Whether `update` adds an entry to the conversation, rather than change
/// one in place or touch only the bottom pane.
fn adds_entry(update: &TurnUpdate) -> bool {
    matches!(
        update,
        TurnUpdate::PatchPreview { .. }
            | TurnUpdate::ReasoningStarted(_)
            | TurnUpdate::ToolStarted { .. }
            | TurnUpdate::SteeringConsumed(..)
            | TurnUpdate::Work(_)
            | TurnUpdate::CompressionFailed(_)
            | TurnUpdate::ContextWindowLearned(_)
            | TurnUpdate::BackgroundUpdates(_)
    )
}
