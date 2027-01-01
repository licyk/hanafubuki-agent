// Modified from OpenAI Codex rust-v0.93.0 (Apache-2.0).

//! A reopened session shown from its start: its header, then the cells of
//! what it said so far; and the cells of an older page of its transcript,
//! which the owned transcript loads as the reader nears its start.

use hanafubuki_agent_session_types::AgentToolCallDisplay;

use super::ChatWidget;
use crate::agent_bridge::{HooksCall, OpenedSession, ReplayedItem};
use crate::app_event::{AgentCommand, AppEvent, Op};
use crate::history_cell::{self, HistoryCell, ToolCallCell, ToolGroup};
use crate::user_message::image_rows;

#[cfg(not(test))]
const HEADER_VERSION: &str = env!("CARGO_PKG_VERSION");
// The header sizes its border from the version before the terminal is drawn.
#[cfg(test)]
const HEADER_VERSION: &str = "0.1.0";

impl ChatWidget {
    /// Shows the session from its start. What the previous session left
    /// running is gone with it, and so is what waited for it: a call
    /// waiting for its display will have none.
    pub(super) fn on_session_opened(&mut self, opened: OpenedSession) {
        let session_id = opened.target.session_id();
        self.switch_input_target(opened.target);
        self.welcome =
            crate::welcome::Welcome::new(opened.transcript.is_empty() && opened.older.is_none());
        self.welcome.configure(&self.preferences);
        if self.bottom_pane.composer.access.notice().is_some() || !self.server_inputs.is_empty() {
            self.bottom_pane
                .composer
                .set_access(if session_id.is_some() {
                    crate::bottom_pane::Access::Syncing
                } else {
                    crate::bottom_pane::Access::Ready
                });
        }
        self.input_queue.reset();

        self.acknowledging_inputs.clear();
        self.reset_async_questions();
        self.user_shell = opened.commands.standalone;
        self.session_read_only = false;
        self.active_turn = opened.running;
        self.input_queue.shown_prompts = opened
            .transcript
            .iter()
            .filter_map(|item| match item {
                ReplayedItem::User { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect();
        let uncertain = session_id.and_then(|session| {
            self.input_queue
                .reconcile_steering(session, opened.running, opened.consumed)
        });
        self.restored_commands.clear();
        if let Some(turn) = opened.running {
            let key = (turn.session_id.value(), turn.turn_id.value());
            self.restored_commands
                .extend(opened.commands.calls.iter().map(|c| (key, c.id.clone())));
        }
        self.sync_pending_input();
        if self.session_open {
            for command in ["archive", "delete", "rename"] {
                self.bottom_pane.close_command_views(command);
            }
            self.bottom_pane.discard_reports();
        }
        self.completed_plan = None;
        self.replay_turns.borrow_mut().clear();
        self.turn_tools = None;
        self.pending_completed_answer = None;
        self.assistant_message = None;
        self.running_tools.clear();
        self.executing_tools.clear();
        for (call_id, cell) in std::mem::take(&mut self.awaiting_display) {
            cell.update(|cell| {
                cell.show(
                    &call_id,
                    AgentToolCallDisplay {
                        group: None,
                        subject: None,
                        display: None,
                    },
                )
            });
        }
        self.tool_group = None;
        self.live_thinking.clear();
        self.live_patch_preview.clear();
        self.work_entries.clear();
        self.stream_controller = None;
        self.plan_stream_controller = None;
        self.bottom_pane.dismiss_all_requests();
        self.bottom_pane.set_task_running(false);
        self.set_compacting(false);
        self.background_hold = false;
        self.bottom_pane.composer.set_background_tab_queues(false);
        self.transient_status = false;
        self.had_work_activity = false;
        if let Some(directory) = opened.directory {
            self.directory = directory.clone();
            self.appearance.values_mut().directory = directory;
        }
        self.mode = opened.mode;
        self.session_open = session_id.is_some();
        self.setup_needed = opened.setup_needed;
        let values = self.appearance.values_mut();
        values.model = opened.model.clone();
        values.status = opened.status.map(|status| *status);
        self.bottom_pane.set_waiting(None);
        self.sync_status_line();
        let header = history_cell::SessionHeaderHistoryCell::new(
            opened.model,
            self.directory.clone(),
            HEADER_VERSION,
        );
        if let Some(notice) = self.appearance.update_notice() {
            header.set_update_notice(Some(notice.clone()));
        }
        self.add_to_history(header.clone());
        self.session_header = Some(header);
        // The owned transcript loads the earlier messages instead.
        if opened.older.is_some() && !self.owned_transcript {
            self.add_to_history(history_cell::new_info_event(
                "Earlier messages are not shown.".to_string(),
                None,
            ));
        }
        for item in &opened.transcript {
            if let ReplayedItem::PermissionReview(review) = item {
                let work = crate::agent_bridge::WorkSnapshot::from(review.clone());
                self.work_entries.insert(
                    work.id.clone(),
                    history_cell::LiveCell::new(history_cell::WorkCell::new(work.clone())),
                );
            }
        }
        for cell in self.replayed_cells(opened.transcript) {
            self.add_boxed_history(cell);
        }
        if let Some(message) = uncertain {
            self.unconfirmed_input(message);
        }
        if let Some(turn) = opened.running {
            self.on_task_started();
            self.turn_tools = self
                .replay_turns
                .borrow()
                .get(&(turn.session_id.value(), turn.turn_id.value()))
                .cloned();
            for command in opened.commands.calls {
                let id = command.id;
                self.on_tool_started(
                    id.clone(),
                    "exec_command".into(),
                    command.subject,
                    command.user,
                    None,
                );
                if let Some((_, entry)) = self.running_tools.iter().find(|(call, _)| call == &id) {
                    let now = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_millis();
                    let elapsed = now.saturating_sub(command.started_at);
                    entry.update(|cell| {
                        cell.started_ago(&id, std::time::Duration::from_millis(elapsed as u64))
                    });
                }
            }
        }
        if let Some(work) = opened.work {
            if work.committed {
                // The committed summary above already occupies its history position.
                self.work_entries.insert(
                    work.id.clone(),
                    history_cell::LiveCell::new(history_cell::WorkCell::new(work)),
                );
            } else {
                self.on_work(work);
            }
        }
        self.had_work_activity = false;
        // Only a missing Provider has anything to do on the Providers page.
        // A missing model is chosen with `/model` (or by the policy), so the
        // person is told and stays where the conversation will run.
        if self.setup_needed.provider {
            self.open_setup();
        } else if self.setup_needed.model {
            self.add_info_message(crate::agent_bridge::MODEL_NOT_CHOSEN.to_string());
        }
        if !self.hooks_checked {
            self.hooks_checked = true;
            self.app_event_tx
                .send(AppEvent::Op(Op::Command(AgentCommand::Hooks(
                    HooksCall::Check,
                ))));
        }
    }

    fn replayed_turn(&self, key: (u64, u64)) -> std::sync::Arc<history_cell::TurnTools> {
        self.replay_turns
            .borrow_mut()
            .entry(key)
            .or_insert_with(|| history_cell::TurnTools::new(self.fold_enabled.clone()))
            .clone()
    }

    /// The cells of replayed transcript items, oldest first. Consecutive
    /// calls of the same group share one, as they did live.
    pub(crate) fn replayed_cells(&self, items: Vec<ReplayedItem>) -> Vec<Box<dyn HistoryCell>> {
        let mut cells: Vec<Box<dyn HistoryCell>> = Vec::new();
        let mut tool_group: Option<ToolCallCell> = None;
        for item in items {
            if let ReplayedItem::UserShellCommand {
                turn: Some(key),
                call_id,
                ..
            }
            | ReplayedItem::Tool {
                turn: Some(key),
                call_id,
                ..
            } = &item
            {
                if self.restored_commands.contains(&(*key, call_id.clone())) {
                    continue;
                }
            }
            let group = match &item {
                ReplayedItem::Tool { name, group, .. } if self.preferences.group_tool_calls => {
                    ToolGroup::for_hint(name, *group)
                }
                ReplayedItem::Tool { name, .. } => ToolGroup::for_name(name),
                _ => None,
            };
            if group.is_none()
                || tool_group
                    .as_ref()
                    .is_some_and(|cell| cell.group() != group)
            {
                if let Some(cell) = tool_group.take() {
                    cells.push(Box::new(history_cell::LiveCell::from_cell(cell)));
                }
            }
            if let Some(marker) =
                replay_owner(&item).and_then(|key| self.replayed_turn(key).marker())
            {
                if let Some(group) = tool_group.take() {
                    cells.push(Box::new(history_cell::LiveCell::from_cell(group)));
                }
                marker.0.mount();
                cells.push(Box::new(marker));
            }
            match item {
                ReplayedItem::TurnTiming {
                    source,
                    turn,
                    timing,
                } => {
                    self.replayed_turn((source, turn)).set_timing(timing);
                }
                ReplayedItem::FinalAnswer {
                    source,
                    turn,
                    message_id: Some(message_id),
                } => {
                    self.replayed_turn((source, turn)).finish(message_id);
                }
                ReplayedItem::FinalAnswer {
                    message_id: None, ..
                } => {}
                ReplayedItem::Unavailable { position, kind } => {
                    cells.push(Box::new(history_cell::new_info_event(
                        format!("History entry {position} ({kind}) could not be displayed."),
                        None,
                    )))
                }
                ReplayedItem::User {
                    text,
                    images,
                    starts_turn,
                } => {
                    let rows = image_rows(images.iter().map(String::as_str));
                    cells.push(Box::new(if starts_turn {
                        history_cell::user_prompt(text, rows)
                    } else {
                        history_cell::steering_prompt(text, rows)
                    }))
                }
                ReplayedItem::Reasoning {
                    turn,
                    item_id,
                    text,
                    duration_millis,
                    truncated,
                } => {
                    let mut cell = history_cell::ThinkingCell::replayed(
                        item_id,
                        text,
                        duration_millis,
                        truncated,
                    );
                    cell.turn = turn.map(|key| self.replayed_turn(key).entry());
                    cells.push(Box::new(cell));
                }
                ReplayedItem::Assistant {
                    text,
                    turn,
                    message_id,
                    ..
                } => {
                    if !text.trim().is_empty() {
                        let mut cell =
                            history_cell::AgentMarkdownCell::new(text, self.directory.clone());
                        cell.work = turn
                            .zip(message_id)
                            .map(|(key, id)| self.replayed_turn(key).message(id));
                        cells.push(Box::new(cell));
                    }
                }
                ReplayedItem::Plan {
                    text,
                    turn,
                    message_id,
                } => {
                    let mut plan =
                        history_cell::ProposedPlanCell::new(text, self.directory.clone());
                    plan.work = turn
                        .zip(message_id)
                        .map(|(key, id)| self.replayed_turn(key).message(id));
                    cells.push(Box::new(plan));
                }
                ReplayedItem::Tool {
                    turn,
                    call_id,
                    name,
                    group: hint,
                    subject,
                    is_error,
                    display,
                } => {
                    let mut cell = history_cell::new_tool_call(call_id.clone(), name, subject)
                        .with_group_hint(hint)
                        .with_grouping(self.preferences.group_tool_calls);
                    if let Some(key) = turn {
                        let state = self.replayed_turn(key);
                        cell.turn = Some(state.entry());
                        if tool_group.as_ref().is_some_and(|group| {
                            group
                                .turn
                                .as_ref()
                                .is_none_or(|old| !std::sync::Arc::ptr_eq(old, &state))
                        }) {
                            if let Some(group) = tool_group.take() {
                                cells.push(Box::new(history_cell::LiveCell::from_cell(group)));
                            }
                        }
                    }
                    cell.complete(&call_id, is_error);
                    cell.show(
                        &call_id,
                        AgentToolCallDisplay {
                            group: None,
                            subject: None,
                            display,
                        },
                    );
                    match tool_group.as_mut() {
                        Some(run) if group.is_some() => run.join(cell),
                        _ if group.is_some() => tool_group = Some(cell),
                        _ => cells.push(Box::new(cell)),
                    }
                }
                ReplayedItem::UserShellCommand {
                    call_id,
                    display,
                    turn,
                } => {
                    let mut shell = history_cell::new_user_shell_command(call_id, display);
                    shell.turn = turn.map(|key| self.replayed_turn(key).entry());
                    cells.push(Box::new(shell));
                }
                ReplayedItem::BackgroundUpdates { updates, turn } => {
                    let mut cell = history_cell::new_background_updates(updates);
                    cell.group_with_work(|| turn.map(|key| self.replayed_turn(key).entry()));
                    cells.push(Box::new(cell));
                }
                ReplayedItem::PermissionReview(work) => {
                    let turn = work.turn.map(|key| self.replayed_turn(key).entry());
                    let mut cell = history_cell::WorkCell::new(work.into());
                    cell.turn = turn;
                    cells.push(Box::new(cell));
                }
                ReplayedItem::Compacted {
                    item_id,
                    summary,
                    turn,
                } => {
                    let mut cell = history_cell::WorkCell::replayed(item_id, summary);
                    cell.turn = turn.map(|key| self.replayed_turn(key).entry());
                    cells.push(Box::new(cell));
                }
            }
        }
        if let Some(cell) = tool_group {
            cells.push(Box::new(history_cell::LiveCell::from_cell(cell)));
        }
        cells
    }
}

fn replay_owner(item: &ReplayedItem) -> Option<(u64, u64)> {
    match item {
        ReplayedItem::Tool { turn, .. }
        | ReplayedItem::UserShellCommand { turn, .. }
        | ReplayedItem::Compacted { turn, .. }
        | ReplayedItem::Plan { turn, .. }
        | ReplayedItem::BackgroundUpdates { turn, .. }
        | ReplayedItem::PermissionReview(hanafubuki_agent_client_types::AgentTranscriptReview {
            turn,
            ..
        })
        | ReplayedItem::Assistant { turn, .. }
        | ReplayedItem::Reasoning { turn, .. } => *turn,
        ReplayedItem::FinalAnswer {
            source,
            turn,
            message_id: Some(_),
        } => Some((*source, *turn)),
        _ => None,
    }
}
