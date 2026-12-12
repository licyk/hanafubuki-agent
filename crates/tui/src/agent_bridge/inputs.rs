//! Server admission, receipt recovery on attach and withdrawal for editing.
use super::{AgentBridge, AgentReply, TurnUpdate};
use crate::user_message::UserMessage;
use hanafubuki_agent_session_types::AgentSessionId;

pub(super) struct InputRead {
    id: uuid::Uuid,
    changed: bool,
}

pub(crate) enum InputReply {
    Shell(AgentSessionId, Box<TurnUpdate>),
    InputProgress(
        AgentSessionId,
        hanafubuki_agent_client_types::AgentInputReceipt,
    ),
    InputsRead {
        session: AgentSessionId,
        read: uuid::Uuid,
        rows: Result<Vec<hanafubuki_agent_client_types::AgentInputReceipt>, String>,
    },
    Released(AgentSessionId, String, Result<(), String>),
    InputRecalled {
        session: AgentSessionId,
        id: String,
        message: UserMessage,
    },
    InputError {
        session: AgentSessionId,
        id: String,
        error: String,
        confirmed_absent: bool,
    },
}

impl AgentBridge {
    pub(super) fn input_reply(&mut self, reply: InputReply) -> Option<TurnUpdate> {
        match reply {
            InputReply::Shell(session, update) => {
                (self.session_id == Some(session)).then_some(*update)
            }
            InputReply::InputProgress(session, receipt) => {
                if self.session_id != Some(session) {
                    return None;
                }
                if let Some(read) = &mut self.input_read {
                    read.changed = true;
                }
                if let hanafubuki_agent_client_types::AgentInputState::Started { turn } =
                    &receipt.state
                {
                    if receipt.draft.is_some()
                        && self
                            .last_followed_start
                            .is_none_or(|last| turn.turn_id > last)
                    {
                        self.followed_inputs.insert(turn.turn_id, receipt);
                        return None;
                    }
                }
                Some(TurnUpdate::InputProgress(receipt))
            }
            InputReply::InputsRead {
                session,
                read,
                rows,
            } => {
                let pending = self.input_read.as_ref()?;
                if pending.id != read || self.session_id != Some(session) {
                    return None;
                }
                // The list has no event cursor. If a notification overtook
                // it, absence from this snapshot cannot mean withdrawal.
                if pending.changed {
                    self.read_inputs(session);
                    return None;
                }
                self.input_read = None;
                Some(TurnUpdate::ServerInputs(rows))
            }
            InputReply::Released(session, id, result) => {
                if self.session_id != Some(session) {
                    return None;
                }
                if result.is_err() {
                    self.read_inputs(session);
                }
                Some(TurnUpdate::InputReleased(id, result))
            }
            InputReply::InputRecalled {
                session,
                id,
                message,
            } => {
                (self.session_id == Some(session)).then_some(TurnUpdate::InputRecalled(id, message))
            }
            InputReply::InputError {
                session,
                id,
                error,
                confirmed_absent,
            } => (self.session_id == Some(session)).then_some(TurnUpdate::InputError(
                id,
                error,
                confirmed_absent,
            )),
        }
    }
    pub(super) fn insert_shell(
        &self,
        turn: hanafubuki_agent_session_types::AgentTurnAccepted,
        message: UserMessage,
    ) -> Option<TurnUpdate> {
        use super::backend::ShellOutcome;
        if self.turn != Some(turn) {
            return Some(TurnUpdate::ShellRefused(
                message,
                "The original turn is no longer running.".into(),
            ));
        }
        let sink = self.sink();
        let backend = self.backend.clone();
        let operation = uuid::Uuid::new_v4();
        self.spawn(async move {
            let command = message.command_body().trim().to_owned();
            let update = match backend.shell(turn, operation, command, sink).await {
                Ok(ShellOutcome::Finished | ShellOutcome::Cancelled) => return Ok(None),
                Ok(ShellOutcome::Rejected(why)) => TurnUpdate::ShellRefused(message, why),
                Ok(ShellOutcome::Failed(why)) => TurnUpdate::Error(why),
                Err(error) => {
                    let call = format!("user-shell-{operation}");
                    let running = backend.read_snapshot(turn.session_id).await.is_ok_and(|snapshot| {
                        snapshot.turn.is_some_and(|t|
                            t.id == turn.turn_id && t.generation == turn.generation &&
                            (t.pending_shell_call_ids.contains(&call) ||
                                snapshot.active_activities.iter().any(|a| a.call_id.as_ref() == Some(&call)))
                        )
                    });
                    if running || backend.tool_display(turn.session_id, Some(turn.turn_id), call).await.ok().flatten().is_some() {
                        return Ok(None);
                    }
                    TurnUpdate::Error(format!(
                        "Could not confirm shell operation {operation}. Check the session before retrying. {error}"
                    ))
                }
            };
            Ok(Some(AgentReply::Input(InputReply::Shell(
                turn.session_id, Box::new(update),
            ))))
        });
        None
    }

    pub(super) fn enqueue_input(
        &self,
        session: AgentSessionId,
        id: String,
        message: UserMessage,
        shell: bool,
    ) {
        let backend = self.backend.clone();
        let sink = self.sink();
        let sender = self.app_event_tx.clone();
        let observer = std::sync::Arc::new(move |row| {
            sender.send(crate::app_event::AppEvent::AgentReply(AgentReply::Input(
                InputReply::InputProgress(session, row),
            )))
        });
        self.spawn(async move {
            let reply = match backend
                .enqueue_input(session, id.clone(), message, shell, sink, observer)
                .await
            {
                Ok(row) => InputReply::InputProgress(session, row),
                Err(error) => match backend.input_receipts(session).await {
                    Ok(rows) => match rows.into_iter().find(|row| row.id == id) {
                        Some(row) => InputReply::InputProgress(session, row),
                        None => InputReply::InputError {
                            session,
                            id,
                            error,
                            confirmed_absent: true,
                        },
                    },
                    Err(_) => InputReply::InputError {
                        session,
                        id,
                        error,
                        confirmed_absent: false,
                    },
                },
            };
            Ok(Some(AgentReply::Input(reply)))
        });
    }

    pub(super) fn read_inputs(&mut self, session: AgentSessionId) {
        if self.session_id != Some(session) {
            return;
        }
        let read = uuid::Uuid::new_v4();
        self.input_read = Some(InputRead {
            id: read,
            changed: false,
        });
        let backend = self.backend.clone();
        self.spawn(async move {
            let rows = backend.input_receipts(session).await;
            Ok(Some(AgentReply::Input(InputReply::InputsRead {
                session,
                read,
                rows,
            })))
        });
    }

    pub(super) fn release_input(
        &self,
        session: AgentSessionId,
        id: String,
        recall: Option<UserMessage>,
    ) {
        let backend = self.backend.clone();
        self.spawn(async move {
            let result = backend
                .release_input(session, id.clone(), recall.is_some())
                .await;
            let reply = match (recall, result) {
                (Some(message), Ok(())) => InputReply::InputRecalled {
                    session,
                    id,
                    message,
                },
                (_, result) => InputReply::Released(session, id, result),
            };
            Ok(Some(AgentReply::Input(reply)))
        });
    }
}
