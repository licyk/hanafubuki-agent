//! Queued input stays on the server when its terminal disconnects.
use super::{BackendFuture, Remote};
use crate::user_message::UserMessage;
use hanafubuki_agent_app_server_protocol::{
    input::{InputId, SessionInput, SubmitInput},
    method, ContentBlock, SessionIdParams,
};
use hanafubuki_agent_client_types::AgentInputReceipt;
use hanafubuki_agent_session_types::{AgentEventSink, AgentSessionId};
use std::sync::Arc;

pub type InputObserver = Arc<dyn Fn(AgentInputReceipt) + Send + Sync>;

pub trait InputBackend {
    fn enqueue_input(
        &self,
        session: AgentSessionId,
        id: String,
        message: UserMessage,
        shell: bool,
        sink: Arc<dyn AgentEventSink>,
        observer: InputObserver,
    ) -> BackendFuture<'_, AgentInputReceipt>;
    fn input_receipts(&self, session: AgentSessionId) -> BackendFuture<'_, Vec<AgentInputReceipt>>;
    fn release_input(
        &self,
        session: AgentSessionId,
        id: String,
        queued_only: bool,
    ) -> BackendFuture<'_, ()>;
}

#[cfg(test)]
impl InputBackend for super::Local {
    fn enqueue_input(
        &self,
        session: AgentSessionId,
        id: String,
        message: UserMessage,
        shell: bool,
        sink: Arc<dyn AgentEventSink>,
        observer: InputObserver,
    ) -> BackendFuture<'_, AgentInputReceipt> {
        Box::pin(async move {
            let input = if shell {
                hanafubuki_agent::AgentSubmittedInput::Shell(shell_command(&message)?)
            } else {
                hanafubuki_agent::AgentSubmittedInput::Message(hanafubuki_agent::AgentTurnRequest {
                    images: message.request_images(),
                    text: message.text,
                    host: Default::default(),
                    skills: Vec::new(),
                })
            };
            let ticket = self
                .agent
                .accept_input(session, id, input, true, sink, observer)?;
            let state = ticket.changes.borrow().clone();
            Ok(AgentInputReceipt {
                id: ticket.id,
                state,
                draft: ticket.draft,
            })
        })
    }
    fn input_receipts(&self, session: AgentSessionId) -> BackendFuture<'_, Vec<AgentInputReceipt>> {
        Box::pin(async move { Ok(self.agent.input_receipts(session)) })
    }
    fn release_input(
        &self,
        session: AgentSessionId,
        id: String,
        queued_only: bool,
    ) -> BackendFuture<'_, ()> {
        Box::pin(async move { self.agent.release_input(session, &id, queued_only) })
    }
}

impl Remote {
    pub(super) fn local_receipt(
        &self,
        peer: u64,
        mut row: AgentInputReceipt,
    ) -> Result<AgentInputReceipt, String> {
        if let hanafubuki_agent_client_types::AgentInputState::Started { turn } = &mut row.state {
            if turn.session_id.value() != peer {
                return Err("The receipt named another session.".into());
            }
            turn.session_id = self.local_id(peer);
        }
        Ok(row)
    }

    pub(super) async fn submit_input(
        &self,
        session: AgentSessionId,
        id: String,
        message: UserMessage,
        shell: bool,
        when_idle: bool,
    ) -> Result<AgentInputReceipt, String> {
        let peer = self.peer_of(session)?;
        let input = if shell {
            SessionInput::Shell {
                command: shell_command(&message)?,
            }
        } else {
            let mut content_blocks = vec![ContentBlock::Text { text: message.text }];
            content_blocks.extend(
                self.images(peer, message.images)
                    .await?
                    .into_iter()
                    .map(|image| ContentBlock::Image { image }),
            );
            SessionInput::Message { content_blocks }
        };
        let receipt: AgentInputReceipt = self
            .service
            .request(
                method::METHOD_INPUT_SUBMIT,
                &SubmitInput {
                    session_id: peer,
                    operation_id: id.clone(),
                    input,
                    when_idle,
                    wait_for_admission: !when_idle,
                },
            )
            .await?;
        if receipt.id != id {
            return Err("The server returned a different input ID.".into());
        }
        self.local_receipt(peer, receipt)
    }
}
impl InputBackend for Remote {
    fn enqueue_input(
        &self,
        session: AgentSessionId,
        id: String,
        message: UserMessage,
        shell: bool,
        _sink: Arc<dyn AgentEventSink>,
        _observer: InputObserver,
    ) -> BackendFuture<'_, AgentInputReceipt> {
        Box::pin(self.submit_input(session, id, message, shell, true))
    }
    fn input_receipts(&self, session: AgentSessionId) -> BackendFuture<'_, Vec<AgentInputReceipt>> {
        Box::pin(async move {
            let peer = self.peer_of(session)?;
            let rows: Vec<AgentInputReceipt> = self
                .service
                .request(
                    method::METHOD_INPUT_LIST,
                    &SessionIdParams { session_id: peer },
                )
                .await?;
            rows.into_iter()
                .map(|row| self.local_receipt(peer, row))
                .collect()
        })
    }
    fn release_input(
        &self,
        session: AgentSessionId,
        id: String,
        queued_only: bool,
    ) -> BackendFuture<'_, ()> {
        Box::pin(async move {
            let _: serde_json::Value = self
                .service
                .request(
                    method::METHOD_INPUT_RELEASE,
                    &InputId {
                        session_id: self.peer_of(session)?,
                        operation_id: id,
                        queued_only,
                    },
                )
                .await?;
            Ok(())
        })
    }
}

pub(super) fn shell_command(message: &UserMessage) -> Result<String, String> {
    let command = message.command_body().trim();
    if command.is_empty() || !message.images.is_empty() {
        return Err("a shell input needs a command and accepts no images".into());
    }
    Ok(command.to_owned())
}

impl Remote {
    pub(super) async fn admit_message(
        &self,
        session: AgentSessionId,
        operation: uuid::Uuid,
        message: UserMessage,
        shell: bool,
    ) -> Result<hanafubuki_agent_session_types::AgentTurnAccepted, String> {
        use hanafubuki_agent_client_types::AgentInputState;
        let id = operation.to_string();
        let peer = self.peer_of(session)?;
        let uncertain = |error: &str| {
            format!(
            "Could not confirm input {id} in session {peer}. Check the session before sending again. {error}"
        )
        };
        let receipt = match self
            .submit_input(session, id.clone(), message, shell, false)
            .await
        {
            Ok(row) => row,
            Err(error) => {
                // The server may already own the request. A read can recover
                // the result without submitting a second operation.
                self.input_receipts(session)
                    .await
                    .map_err(|_| uncertain(&error))?
                    .into_iter()
                    .find(|row| row.id == id)
                    .ok_or_else(|| uncertain(&error))?
            }
        };
        let result = match receipt.state {
            AgentInputState::Started { turn } => {
                hanafubuki_agent_foundation::startup_timings::mark("admission");
                Ok(turn)
            }
            AgentInputState::Failed { message } => Err(message),
            AgentInputState::Cancelled | AgentInputState::Returned => {
                Err("The input did not start.".into())
            }
            AgentInputState::Queued | AgentInputState::Submitting => {
                return Err(uncertain("Admission is still pending."));
            }
        };
        let _ = self.release_input(session, id, false).await;
        result
    }
}
