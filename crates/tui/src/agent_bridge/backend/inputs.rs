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
        self.service
            .request(
                method::METHOD_INPUT_SUBMIT,
                &SubmitInput {
                    session_id: peer,
                    operation_id: id,
                    input,
                    when_idle,
                    wait_for_admission: !when_idle,
                },
            )
            .await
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
            self.service
                .request(
                    method::METHOD_INPUT_LIST,
                    &SessionIdParams {
                        session_id: self.peer_of(session)?,
                    },
                )
                .await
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

fn shell_command(message: &UserMessage) -> Result<String, String> {
    let command = message
        .text
        .strip_prefix('!')
        .unwrap_or(&message.text)
        .trim();
    if command.is_empty() || !message.images.is_empty() {
        return Err("a shell input needs a command and accepts no images".into());
    }
    Ok(command.to_owned())
}

impl Remote {
    pub(super) async fn admit_message(
        &self,
        session: AgentSessionId,
        message: UserMessage,
        shell: bool,
    ) -> Result<hanafubuki_agent_session_types::AgentTurnAccepted, String> {
        let id = uuid::Uuid::new_v4().to_string();
        let receipt = self
            .submit_input(session, id.clone(), message, shell, false)
            .await?;
        hanafubuki_agent_foundation::startup_timings::mark("admission");
        let result = match receipt.state {
            hanafubuki_agent_client_types::AgentInputState::Started { mut turn } => {
                turn.session_id = session;
                Ok(turn)
            }
            hanafubuki_agent_client_types::AgentInputState::Failed { message } => Err(message),
            _ => Err("the server did not confirm turn admission".into()),
        };
        let _ = self.release_input(session, id, false).await;
        result
    }
}
