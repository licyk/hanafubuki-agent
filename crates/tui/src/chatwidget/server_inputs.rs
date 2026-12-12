//! Pending drafts are editable once the server confirms their withdrawal.
use super::ChatWidget;
use crate::app_event::{AppEvent, Op};
use crate::user_message::{ImageSource, MessageImage, UserMessage};
use hanafubuki_agent_client_types::{AgentInputDraft, AgentInputReceipt, AgentInputState};

pub(super) struct Pending {
    id: String,
    message: UserMessage,
    accepted: bool,
    submitted: bool,
    awaiting_recovery: bool,
    shell: bool,
}

impl ChatWidget {
    pub(super) fn queue_on_server(&mut self, message: UserMessage, shell: bool) {
        let id = uuid::Uuid::new_v4().to_string();
        self.server_inputs.push(Pending {
            id: id.clone(),
            message,
            submitted: false,
            awaiting_recovery: false,
            shell,
            accepted: false,
        });
        self.submit_next_input();
        self.sync_pending_input();
    }
    fn submit_next_input(&mut self) {
        if self
            .server_inputs
            .iter()
            .any(|p| p.submitted && !p.accepted)
        {
            return;
        }
        if let Some(p) = self.server_inputs.iter_mut().find(|p| !p.submitted) {
            p.submitted = true;
            self.app_event_tx.send(AppEvent::Op(Op::QueueInput {
                id: p.id.clone(),
                message: p.message.clone(),
                shell: p.shell,
            }));
        }
    }
    pub(super) fn server_queue_preview(&self, preview: &mut crate::bottom_pane::PendingInput) {
        for input in &self.server_inputs {
            let group = if !input.accepted {
                &mut preview.sending
            } else if self.input_queue.in_review() {
                &mut preview.held
            } else {
                &mut preview.queued
            };
            group.push(crate::user_message::display_text(&input.message.text));
        }
    }
    pub(super) fn recall_server_input(&mut self) -> bool {
        let Some(last) = self.server_inputs.last() else {
            return false;
        };
        if !last.submitted {
            let pending = self.server_inputs.pop().expect("the draft exists");
            self.bottom_pane.restore_draft(pending.message);
            self.sync_pending_input();
        } else if last.accepted {
            self.app_event_tx.send(AppEvent::Op(Op::ReleaseInput {
                id: last.id.clone(),
                recall: Some(last.message.clone()),
            }));
        } else {
            self.add_info_message("Waiting for the server to confirm this input.".into());
        }
        true
    }
    pub(super) fn recalled_input(&mut self, id: String, message: UserMessage) {
        self.server_inputs.retain(|p| p.id != id);
        self.bottom_pane.restore_draft(message);
        self.sync_pending_input();
    }
    pub(super) fn input_error(&mut self, id: String, error: String, confirmed_absent: bool) {
        self.add_error_message(error);
        if let Some(at) = self.server_inputs.iter().position(|p| p.id == id) {
            if !confirmed_absent {
                self.server_inputs[at].awaiting_recovery = true;
                self.add_info_message(
                    "Reconnect to check whether the server accepted this input.".into(),
                );
                return;
            }
            let pending = self.server_inputs.remove(at);
            self.bottom_pane.restore_draft(pending.message);
        }
        self.sync_pending_input();
    }
    pub(super) fn server_receipts(&mut self, rows: Vec<AgentInputReceipt>) {
        if let Some(index) = self
            .server_inputs
            .iter()
            .position(|p| p.awaiting_recovery && !rows.iter().any(|row| row.id == p.id))
        {
            let pending = self.server_inputs.remove(index);
            self.bottom_pane.restore_draft(pending.message);
        }
        for row in rows.iter().filter(|r| {
            r.draft.is_none()
                && !matches!(
                    r.state,
                    AgentInputState::Queued | AgentInputState::Submitting
                )
        }) {
            if self.acknowledging_inputs.insert(row.id.clone()) {
                if let AgentInputState::Failed { message } = &row.state {
                    self.add_error_message(message.clone());
                }
                self.app_event_tx.send(AppEvent::Op(Op::ReleaseInput {
                    id: row.id.clone(),
                    recall: None,
                }));
            }
        }
        // A second terminal may have withdrawn a receipt while this terminal was away.
        self.server_inputs
            .retain(|p| !p.accepted || rows.iter().any(|r| r.id == p.id));
        self.acknowledging_inputs
            .retain(|id| rows.iter().any(|r| &r.id == id));
        self.apply_input_receipts(rows);
    }
    pub(super) fn apply_input_receipts(&mut self, rows: Vec<AgentInputReceipt>) {
        for row in rows {
            if self.acknowledging_inputs.contains(&row.id) || row.draft.is_none() {
                continue;
            }
            let at = self.server_inputs.iter().position(|p| p.id == row.id);
            match row.state {
                AgentInputState::Queued | AgentInputState::Submitting => {
                    if let Some(p) = at {
                        self.server_inputs[p].accepted = true;
                        self.server_inputs[p].awaiting_recovery = false;
                    } else if let Some(draft) = row.draft {
                        self.server_inputs.push(Pending {
                            id: row.id,
                            shell: draft.shell,
                            submitted: true,
                            awaiting_recovery: false,
                            message: message(draft),
                            accepted: true,
                        });
                    }
                }
                state => {
                    if !self.acknowledging_inputs.insert(row.id.clone()) {
                        continue;
                    }
                    let pending = at.map(|i| self.server_inputs.remove(i));
                    match state {
                        AgentInputState::Returned => {
                            if let Some(msg) = pending
                                .map(|p| p.message)
                                .or_else(|| row.draft.map(message))
                            {
                                self.bottom_pane.restore_draft(msg);
                            }
                        }
                        AgentInputState::Failed { message: why } => {
                            self.add_error_message(why);
                            if let Some(msg) = pending
                                .map(|p| p.message)
                                .or_else(|| row.draft.map(message))
                            {
                                self.bottom_pane.restore_draft(msg);
                            }
                        }
                        AgentInputState::Started { .. } => {
                            if let Some(p) = pending {
                                p.message.remove_pasted_files();
                                if !row.draft.is_some_and(|d| d.shell) {
                                    self.add_to_history(crate::history_cell::new_user_prompt(
                                        &p.message,
                                    ));
                                }
                            }
                        }
                        _ => {}
                    }
                    self.app_event_tx.send(AppEvent::Op(Op::ReleaseInput {
                        id: row.id,
                        recall: None,
                    }));
                }
            }
        }
        self.submit_next_input();
        self.sync_pending_input();
    }
}

fn message(draft: AgentInputDraft) -> UserMessage {
    UserMessage {
        pastes: Vec::new(),
        text: draft.text,
        kind: if draft.shell {
            crate::user_message::InputKind::Shell
        } else {
            Default::default()
        },
        images: draft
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
            .collect(),
    }
}
