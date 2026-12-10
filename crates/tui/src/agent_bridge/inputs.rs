//! Server admission, receipt recovery on attach and withdrawal for editing.
use super::{AgentBridge, AgentReply, TurnUpdate};
use crate::user_message::UserMessage;
use hanafubuki_agent_session_types::AgentSessionId;

pub(crate) enum InputReply {
    InputProgress(
        AgentSessionId,
        hanafubuki_agent_client_types::AgentInputReceipt,
    ),
    InputsRead {
        session: AgentSessionId,
        read: u64,
        rows: Vec<hanafubuki_agent_client_types::AgentInputReceipt>,
    },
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
            InputReply::InputProgress(session, receipt) => {
                if self.session_id != Some(session) {
                    return None;
                }
                if let hanafubuki_agent_client_types::AgentInputState::Started { turn } =
                    &receipt.state
                {
                    if self.following.is_some()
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
            } => (self.input_read == read && self.session_id == Some(session))
                .then_some(TurnUpdate::ServerInputs(rows)),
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
        self.input_read += 1;
        let read = self.input_read;
        let backend = self.backend.clone();
        self.spawn(async move {
            let rows = backend.input_receipts(session).await?;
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
            backend
                .release_input(session, id.clone(), recall.is_some())
                .await?;
            Ok(recall.map(|message| {
                AgentReply::Input(InputReply::InputRecalled {
                    session,
                    id,
                    message,
                })
            }))
        });
    }
}
