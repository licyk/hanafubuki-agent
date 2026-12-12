//! Starting a turn: with a message the person sent, or with a command the
//! person typed after `!`, which runs with no model. Either answer comes
//! back as a reply: the turn accepted, or why it was not. A message's
//! images go with it, read from their files by the Agent, which keeps its
//! own copy: once the turn is accepted, the clipboard images' copies are
//! removed.

use hanafubuki_agent_session_types::AgentSessionId;

use super::{AgentBridge, AgentReply, TurnUpdate};
use crate::app_event::AppEvent;
use crate::user_message::UserMessage;

/// What a turn starts with.
pub(super) enum Start {
    Message(UserMessage),
    ShellCommand(String),
}

impl AgentBridge {
    pub(super) fn admission(
        &mut self,
        operation: uuid::Uuid,
        result: Result<hanafubuki_agent_session_types::AgentTurnAccepted, (String, UserMessage)>,
    ) -> Option<TurnUpdate> {
        if self.admitting != Some(operation) {
            return None;
        }
        self.admitting = None;
        match result {
            Ok(turn) => {
                if self.turn_running {
                    self.turn = Some(turn);
                }
                None
            }
            Err((error, draft)) => {
                self.turn_running = false;
                Some(TurnUpdate::Ended(super::TurnEnd::NotStarted {
                    error,
                    draft,
                }))
            }
        }
    }

    pub(super) fn enter_plan(
        &mut self,
        message: UserMessage,
    ) -> Result<Option<TurnUpdate>, String> {
        use hanafubuki_agent_session_types::AgentSessionMode;
        let session = match self.current() {
            Ok(session) => session,
            Err(error) => return Ok(Some(TurnUpdate::PlanEntered(message, Err(error)))),
        };
        if session.mode == AgentSessionMode::Plan
            && message.text.is_empty()
            && session.implementable_plan.is_some()
        {
            return self.offer_plan(session);
        }
        let backend = self.backend.clone();
        let has_task = !message.text.is_empty();
        let result = super::workspace::block_on_backend(&self.io, move || async move {
            if has_task && session.model.is_empty() {
                return Err("Choose a model to plan this task.".into());
            }
            backend
                .set_session_mode(session, AgentSessionMode::Plan)
                .await
                .map(|_| ())
        });
        Ok(Some(TurnUpdate::PlanEntered(message, result)))
    }

    pub(super) fn offer_plan(
        &self,
        session: hanafubuki_agent_session_types::AgentSessionRuntimeSnapshot,
    ) -> Result<Option<TurnUpdate>, String> {
        use hanafubuki_agent_session_types::{AgentContextRequest, AgentPlanImplementationRequest};
        let Some(message_id) = session.implementable_plan else {
            return Ok(None);
        };
        let request = AgentPlanImplementationRequest {
            session_id: session.id,
            generation: session.generation,
            revision: session.revision,
            message_id,
        };
        let backend = self.backend.clone();
        let context = super::workspace::block_on_backend(&self.io, move || async move {
            backend.session_context(session.id).await
        });
        let usage = context
            .ok()
            .and_then(|ctx| {
                let count = match ctx.request {
                    AgentContextRequest::Sent(sent) => sent
                        .reported
                        .map_or(sent.composition.total_tokens, |r| r.input_tokens),
                    AgentContextRequest::Next(next) => next.total_tokens,
                    AgentContextRequest::Unavailable(_) => return None,
                };
                Some(match ctx.context_window_tokens {
                    Some(limit) => format!("Current context: {count} / {limit} tokens"),
                    None => format!("Current context: {count} tokens"),
                })
            })
            .unwrap_or_else(|| "Context size unavailable".into());
        Ok(Some(TurnUpdate::PlanOffer(request, usage)))
    }

    pub(super) fn start_turn(&mut self, session_id: AgentSessionId, start: Start) {
        let operation = uuid::Uuid::new_v4();
        self.admitting = Some(operation);
        self.turn_running = true;
        let sink = self.sink();
        let app_event_tx = self.app_event_tx.clone();
        let backend = self.backend.clone();
        self.io.handle().spawn(async move {
            let (draft, shell) = match start {
                Start::Message(message) => (message, false),
                Start::ShellCommand(command) => {
                    (UserMessage::from_text(format!("!{command}")), true)
                }
            };
            let result = match backend
                .submit_turn(session_id, operation, draft.clone(), shell, sink)
                .await
            {
                Ok(turn) => {
                    draft.remove_pasted_files();
                    Ok(turn)
                }
                Err(error) => Err((error, draft)),
            };
            app_event_tx.send(AppEvent::AgentReply(AgentReply::Admission {
                operation,
                result,
            }));
        });
    }
}

/// A `!command` that met a running turn: back to the composer as typed.
pub(super) fn undelivered_command(command: &str) -> TurnUpdate {
    TurnUpdate::Undelivered(UserMessage::from_text(format!("!{command}")))
}
