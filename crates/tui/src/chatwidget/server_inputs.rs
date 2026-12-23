//! Pending drafts are editable once the server confirms their withdrawal.
use super::ChatWidget;
use crate::app_event::{AppEvent, Op};
use crate::user_message::{ImageSource, MessageImage, UserMessage};
use hanafubuki_agent_client_types::{AgentInputDraft, AgentInputReceipt, AgentInputState};

pub(super) struct Pending {
    id: String,
    message: UserMessage,
    local: bool,
    delivery: Delivery,
}

#[derive(PartialEq, Eq)]
enum Delivery {
    Unsent,
    Sending,
    Queued,
    Submitting,
    Recalling,
    Uncertain,
    Releasing,
    Returned,
}

impl ChatWidget {
    // Input and transport events share a channel. A loss of control can
    // land between the key and the operation it posted.
    pub(crate) fn block_unavailable_op(&mut self, op: &Op) -> bool {
        use crate::agent_bridge::SessionCall;
        use crate::app_event::AgentCommand;
        let access = self.bottom_pane.composer.access;
        let Some(reason) = access.notice() else {
            return false;
        };
        match op {
            Op::Command(AgentCommand::Resume(_)) if access.allows("resume") => return false,
            Op::Command(AgentCommand::Session(SessionCall::Clear(_))) if access.allows("new") => {
                return false
            }
            Op::Command(AgentCommand::Session(SessionCall::Remote(_)))
                if access.allows("remote") =>
            {
                return false
            }
            Op::UserInput(message) | Op::ShellInTurn { message, .. } => {
                self.bottom_pane.restore_draft(message.clone())
            }
            Op::UserShellCommand(command) => {
                self.bottom_pane.restore_draft(UserMessage::shell(command))
            }
            Op::Command(AgentCommand::EnterPlan(message)) => {
                self.restore_plan_draft(message.clone())
            }
            Op::Steer { id, .. } => {
                self.on_steered(*id, crate::agent_bridge::SteerOutcome::NotDelivered)
            }
            Op::QueueInput { id, .. } => {
                self.input_error(id.clone(), reason.into(), true);
                return true;
            }
            Op::ReleaseInput { .. } | Op::Approval { .. } | Op::UserInputAnswer { .. }
                if access == crate::bottom_pane::Access::Syncing =>
            {
                return false
            }
            Op::Command(AgentCommand::LoadMentions | AgentCommand::SearchMentionTasks(_)) => {
                return true
            }
            _ => {}
        }
        self.add_error_message(reason.into());
        true
    }

    pub(crate) fn bind_input_target(&mut self, target: crate::agent_bridge::InputTarget) {
        self.bottom_pane.composer.bind_input_target(target);
    }

    pub(super) fn switch_input_target(&mut self, target: crate::agent_bridge::InputTarget) {
        self.abandon_side_request();
        self.finish_async_questions();
        let mut drafts = Vec::new();
        for mut input in self.server_inputs.drain(..) {
            match input.delivery {
                Delivery::Unsent | Delivery::Returned => drafts.push(input.message),
                Delivery::Sending | Delivery::Uncertain | Delivery::Releasing => {
                    if let Some(owner) = self.bottom_pane.composer.input_target() {
                        input.delivery = Delivery::Uncertain;
                        self.unresolved_inputs
                            .entry(owner.clone())
                            .or_default()
                            .push(input);
                    }
                }
                _ => {}
            }
        }
        drafts.extend(self.input_queue.unsent());
        if !drafts.is_empty() {
            self.bottom_pane.restore_draft(UserMessage::join(drafts));
        }
        self.server_inputs = self.unresolved_inputs.remove(&target).unwrap_or_default();
        self.bottom_pane.composer.switch_input_target(target);
    }

    pub(super) fn queued_turn_started(
        &mut self,
        row: hanafubuki_agent_client_types::AgentInputReceipt,
    ) {
        if let hanafubuki_agent_client_types::AgentInputState::Started { turn } = row.state {
            self.active_turn = Some(turn);
            self.user_shell = row.draft.as_ref().is_some_and(|draft| draft.shell);
        }
        self.on_task_started();
        self.apply_input_receipts(vec![row]);
    }

    pub(super) fn queue_on_server(&mut self, message: UserMessage) {
        self.server_inputs.push(Pending {
            id: uuid::Uuid::new_v4().to_string(),
            message,
            local: true,
            delivery: Delivery::Unsent,
        });
        self.submit_next_input();
        self.sync_pending_input();
    }

    /// Do not let an interrupt overtake a queue submission in transit.
    /// The server needs to have bound the input to the interrupted turn.
    pub(super) fn submit_next_input(&mut self) {
        if self.bottom_pane.composer.access.notice().is_some() {
            return;
        }
        if self
            .server_inputs
            .iter()
            .any(|p| p.delivery == Delivery::Sending)
        {
            return;
        }
        if let Some(target) = self.input_queue.pending_interrupt() {
            self.app_event_tx
                .send(AppEvent::Op(Op::InterruptTurn(target)));
            return;
        }
        if self.input_queue.interrupting()
            || self.input_queue.ending() == Some(super::input_queue::Ending::Interrupted)
            || self
                .server_inputs
                .iter()
                .any(|p| p.delivery == Delivery::Uncertain)
        {
            return;
        }
        if let Some(p) = self
            .server_inputs
            .iter_mut()
            .find(|p| p.delivery == Delivery::Unsent)
        {
            p.delivery = Delivery::Sending;
            self.app_event_tx.send(AppEvent::Op(Op::QueueInput {
                id: p.id.clone(),
                message: p.message.clone(),
                shell: p.message.kind == crate::user_message::InputKind::Shell,
            }));
        }
    }

    pub(super) fn server_queue_preview(&self, preview: &mut crate::bottom_pane::PendingInput) {
        let local = std::mem::take(&mut preview.queued);
        for input in &self.server_inputs {
            let group = match input.delivery {
                Delivery::Sending | Delivery::Unsent | Delivery::Uncertain => &mut preview.sending,
                _ => &mut preview.queued,
            };
            group.push(input.message.queue_text());
        }
        if self.input_queue.in_review() {
            preview.held.extend(local);
        } else {
            preview.local = local;
        }
    }

    pub(super) fn recall_server_input(&mut self) -> bool {
        let Some(last) = self.server_inputs.last_mut() else {
            return false;
        };
        match last.delivery {
            Delivery::Unsent => {
                let pending = self.server_inputs.pop().expect("the draft exists");
                self.show_edited_input(None, pending.message);
                self.sync_pending_input();
            }
            Delivery::Queued => {
                last.delivery = Delivery::Recalling;
                self.async_questions.recalling(&last.id);
                self.app_event_tx.send(AppEvent::Op(Op::ReleaseInput {
                    id: last.id.clone(),
                    recall: Some(last.message.clone()),
                }));
            }
            _ => self.add_info_message("Waiting for the server to confirm this input.".into()),
        }
        true
    }

    pub(super) fn recalled_input(&mut self, id: String, message: UserMessage) {
        self.server_inputs.retain(|p| p.id != id);
        self.show_edited_input(Some(&id), message);
        self.acknowledging_inputs.insert(id);
        self.advance_input_queue();
    }

    pub(super) fn released_input(&mut self, id: String, result: Result<(), String>) {
        if let Err(error) = &result {
            self.add_error_message(error.clone());
        }
        if let Some(p) = self.server_inputs.iter_mut().find(|p| p.id == id) {
            if p.delivery == Delivery::Releasing {
                if result.is_err() {
                    p.local = false;
                }
                p.delivery = Delivery::Returned;
            } else if p.delivery == Delivery::Recalling && result.is_err() {
                p.delivery = Delivery::Queued;
            }
        }
        self.advance_input_queue();
    }

    pub(super) fn input_error(&mut self, id: String, error: String, confirmed_absent: bool) {
        self.add_error_message(error);
        if let Some(at) = self.server_inputs.iter().position(|p| p.id == id) {
            if confirmed_absent {
                let pending = self.server_inputs.remove(at);
                self.bottom_pane.restore_draft(pending.message);
            } else {
                self.server_inputs[at].delivery = Delivery::Uncertain;
                self.add_info_message(
                    "Reconnect to check whether the server accepted this input.".into(),
                );
            }
        }
        self.submit_next_input();
        self.advance_input_queue();
    }

    pub(super) fn receipts_read(&mut self, rows: Result<Vec<AgentInputReceipt>, String>) {
        use crate::bottom_pane::Access;
        let waiting = self.bottom_pane.composer.access == Access::Syncing;
        let rows = match rows {
            Ok(rows) => rows,
            Err(why) => {
                if waiting {
                    self.bottom_pane.composer.set_access(Access::Unavailable);
                }
                self.add_error_message(format!("Could not read queued inputs. {why}"));
                return;
            }
        };
        if waiting {
            self.bottom_pane.composer.set_access(self.ready_access());
        }
        self.server_receipts(rows);
    }

    pub(super) fn server_receipts(&mut self, rows: Vec<AgentInputReceipt>) {
        // Absence from a list can mean a different client acknowledged the
        // input. Never turn that into permission to run the operation again.
        let mut missing = Vec::new();
        self.server_inputs.retain(|p| {
            if rows.iter().any(|row| row.id == p.id) {
                return true;
            }
            if p.delivery == Delivery::Uncertain {
                missing.push(p.message.clone());
            }
            matches!(
                p.delivery,
                Delivery::Sending
                    | Delivery::Unsent
                    | Delivery::Returned
                    | Delivery::Releasing
                    | Delivery::Recalling
            )
        });
        if !missing.is_empty() {
            self.unconfirmed_input(UserMessage::join(missing));
        }
        self.acknowledging_inputs
            .retain(|id| rows.iter().any(|r| &r.id == id));
        self.apply_input_receipts(rows);
    }

    pub(super) fn apply_input_receipts(&mut self, rows: Vec<AgentInputReceipt>) {
        for row in rows {
            if self.acknowledging_inputs.contains(&row.id) {
                continue;
            }
            let at = self.server_inputs.iter().position(|p| p.id == row.id);
            if matches!(
                row.state,
                AgentInputState::Queued | AgentInputState::Submitting
            ) {
                let delivery = if matches!(row.state, AgentInputState::Submitting) {
                    Delivery::Submitting
                } else {
                    Delivery::Queued
                };
                if let Some(i) = at {
                    let p = &mut self.server_inputs[i];
                    if !matches!(p.delivery, Delivery::Recalling | Delivery::Submitting) {
                        p.delivery = delivery;
                    }
                } else if let Some(draft) = row.draft {
                    self.server_inputs.push(Pending {
                        id: row.id,
                        message: message(draft),
                        local: false,
                        delivery,
                    });
                }
                self.sync_pending_input();
                self.request_redraw();
                continue;
            }
            self.acknowledging_inputs.insert(row.id.clone());
            self.app_event_tx.send(AppEvent::Op(Op::ReleaseInput {
                id: row.id,
                recall: None,
            }));
            if matches!(row.state, AgentInputState::Returned) {
                if let Some(p) = at.map(|i| &mut self.server_inputs[i]) {
                    p.delivery = if p.local && self.input_queue.sends_steers_after_interrupt() {
                        Delivery::Releasing
                    } else {
                        Delivery::Returned
                    };
                } else if let Some(draft) = row.draft {
                    self.bottom_pane.restore_draft(message(draft));
                }
                continue;
            }
            let pending = at.map(|i| self.server_inputs.remove(i));
            match row.state {
                AgentInputState::Failed { message: why } => {
                    self.add_error_message(why);
                    if let Some(msg) = pending
                        .map(|p| p.message)
                        .or_else(|| row.draft.map(message))
                    {
                        self.bottom_pane.restore_draft(msg);
                    }
                }
                AgentInputState::Started { turn } => {
                    if let Some(p) = pending {
                        let shell = p.message.kind == crate::user_message::InputKind::Shell;
                        if self.active_turn == Some(turn) {
                            self.user_shell = shell;
                        }
                        if !shell && p.delivery != Delivery::Uncertain {
                            self.show_user_prompt(&p.message, true);
                        }
                    } else if let Some(draft) = row.draft {
                        // Another TUI submitted this turn: the draft names
                        // the message the server started, and this one has no
                        // local pending entry for it.
                        let message = message(draft);
                        let shell = message.kind == crate::user_message::InputKind::Shell;
                        if self.active_turn == Some(turn) {
                            self.user_shell = shell;
                        }
                        if !shell {
                            self.show_user_prompt(&message, true);
                        }
                    }
                }
                _ => {}
            }
        }
        self.submit_next_input();
        self.advance_input_queue();
    }

    /// Server work is always a prefix of the local queue. Wait for its
    /// acknowledgements in either order relative to the turn end.
    pub(super) fn server_prefix_settled(&mut self) -> bool {
        if self.server_inputs.is_empty() {
            return true;
        }
        let interrupted =
            self.input_queue.ending() == Some(super::input_queue::Ending::Interrupted);
        if self.input_queue.interrupting()
            || self.server_inputs.iter().any(|p| {
                p.delivery != Delivery::Returned && !(interrupted && p.delivery == Delivery::Unsent)
            })
        {
            return false;
        }
        let mut returned = Vec::new();
        let mut restore = Vec::new();
        for pending in self.server_inputs.drain(..) {
            if pending.local && interrupted {
                returned.push(pending.message);
            } else {
                restore.push(pending.message);
            }
        }
        if !restore.is_empty() {
            self.bottom_pane.restore_draft(UserMessage::join(restore));
        }
        self.input_queue.prepend(returned);
        true
    }
}

fn message(draft: AgentInputDraft) -> UserMessage {
    let images = draft
        .images
        .into_iter()
        .filter_map(|img| {
            let source = match img.attachment {
                Some(a) => ImageSource::Attachment(a),
                None => ImageSource::Workspace(img.path?.into()),
            };
            Some(MessageImage {
                source,
                name: img.display_name,
            })
        })
        .collect();
    let mut message = UserMessage::received(draft.text, images);
    if draft.shell {
        message.kind = crate::user_message::InputKind::Shell;
    }
    message
}
