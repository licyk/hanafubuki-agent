//! Where a turn's events go: as `session.event` notifications on every
//! connection subscribed to the session.
//!
//! `emit` runs on whatever thread committed the event, so it only formats
//! and hands the frame to a writer task; it never waits for the socket.

use std::sync::Arc;

use crate::routes::Interaction;
use hanafubuki_agent::{
    AgentEvent, AgentEventKind, AgentEventSink, AgentGeneration, AgentSessionId,
    AgentSessionRuntimeSnapshot, AgentTurnId,
};
use hanafubuki_agent_app_server_protocol::frame::Frame;
use hanafubuki_agent_app_server_protocol::method::{
    METHOD_APPROVAL_REQUEST, METHOD_QUESTION_ASK, METHOD_SESSION_EVENT, METHOD_SESSION_STATUS,
};
use hanafubuki_agent_app_server_protocol::payload::{
    ApprovalRequest as ApprovalRequestParams, QuestionAsked, SessionEventParams, SessionStatus,
    SessionStatusParams,
};

/// Forwards a turn's events to one connection. A turn's end also reports the
/// session idle, so a client that only follows statuses knows when to stop
/// waiting.
pub struct EventForwarder {
    /// Where each session's events go *now*. A turn outlives the connection
    /// that started it, so this cannot be that connection's channel: a client
    /// that reconnects and takes the session over is where the rest of the
    /// turn belongs.
    routes: Arc<super::Routes>,
    /// What settles an approval or a question the client will not answer.
    agent: Arc<hanafubuki_agent::AgentApplicationService>,
}

impl EventForwarder {
    pub fn new(
        routes: Arc<super::Routes>,
        agent: Arc<hanafubuki_agent::AgentApplicationService>,
    ) -> Arc<Self> {
        Arc::new(Self { routes, agent })
    }

    /// Sends the session's pending approvals and questions to `to` (a
    /// connection that just resumed it), or to every subscriber when `None`.
    pub(crate) fn restore_pending(&self, snapshot: &AgentSessionRuntimeSnapshot, to: Option<u64>) {
        let Some(turn) = snapshot
            .turn
            .as_ref()
            .filter(|turn| !turn.phase.is_terminal())
        else {
            return;
        };
        for request in self
            .agent
            .pending_approvals(snapshot.id, turn.id, turn.generation)
        {
            self.ask_approval(snapshot.id.value(), turn.id, turn.generation, &request, to);
        }
        if let Some(question) = &snapshot.pending_user_input {
            self.ask_question(snapshot.id.value(), turn.id, turn.generation, question, to);
        }
    }
}

impl AgentEventSink for EventForwarder {
    fn emit(&self, event: AgentEvent) {
        let session_id = event.session_id.value();
        // An approval or a question goes out as a request the client
        // answers, and the turn keeps waiting until it does. A client that
        // did not say it answers them is asked nothing: its silence would
        // otherwise hold the turn until the approval timed out.
        match &event.kind {
            AgentEventKind::ApprovalRequested { request } => {
                if let Some(turn) = event.turn_id {
                    self.ask_approval(session_id, turn, event.generation, request, None);
                }
                return;
            }
            AgentEventKind::UserInputRequested { request } => {
                if let Some(turn) = event.turn_id {
                    self.ask_question(session_id, turn, event.generation, request, None);
                }
                return;
            }
            AgentEventKind::ApprovalResolved { request_id, .. } => self
                .routes
                .resolved(session_id, Interaction::Approval(request_id.value())),
            AgentEventKind::UserInputResolved { resolution } => self.routes.resolved(
                session_id,
                Interaction::Question(resolution.request_id.value()),
            ),
            _ => {}
        }
        let ended = matches!(
            event.kind,
            AgentEventKind::TurnCompleted { .. }
                | AgentEventKind::TurnCancelled { .. }
                | AgentEventKind::TurnFailed { .. }
        );
        let params = serde_json::to_value(SessionEventParams {
            session_id,
            event: serde_json::json!(&event),
        });
        // Nobody follows the session, so there is nobody to tell. The history
        // store keeps the event, and whoever resumes the session is handed it
        // by `session/resume`.
        let frame =
            match params.map(|params| Frame::notification(METHOD_SESSION_EVENT, Some(params))) {
                Ok(frame) => frame,
                Err(error) => {
                    log::debug!("an event could not be encoded for the client: {error}");
                    return;
                }
            };
        let outbounds = self.routes.outbounds(session_id);
        if outbounds.is_empty() {
            return;
        }
        let status = ended.then(|| {
            serde_json::to_value(SessionStatusParams {
                session_id,
                status: SessionStatus::Idle,
            })
            .ok()
            .map(|params| Frame::notification(METHOD_SESSION_STATUS, Some(params)))
        });
        for outbound in outbounds {
            let _ = outbound.send(frame.clone());
            if let Some(status) = status.as_ref().and_then(|status| status.clone()) {
                let _ = outbound.send(status);
            }
        }
    }
}

impl EventForwarder {
    /// Sends `request` as `approval/request`, when the client answers
    /// approvals at all. The kernel's own request id is kept, so the answer
    /// names the request it is waiting on.
    fn ask_approval(
        &self,
        session_id: u64,
        turn_id: AgentTurnId,
        generation: AgentGeneration,
        request: &hanafubuki_agent::ApprovalRequest,
        only: Option<u64>,
    ) {
        let routes = self.routes.interaction(
            session_id,
            Interaction::Approval(request.request_id.value()),
            only,
        );
        if routes.is_empty() {
            return;
        }
        let request_id = request.request_id.value().to_string();
        let refused_supported = routes.iter().all(|route| !route.supported);
        if refused_supported {
            // Fail closed, and now: a client that will not answer must not
            // hold the turn until the approval times out.
            self.refuse(session_id, turn_id, generation, request);
            return;
        }
        for route in routes {
            if !route.supported {
                continue;
            }
            let mut action = request.action.clone();
            if route.display_session.is_some() {
                action.summary = format!(
                    "Subagent {}: {}",
                    self.session_label(session_id),
                    action.summary
                );
            }
            let params = ApprovalRequestParams {
                display_session_id: route.display_session,
                session_id,
                turn_id: turn_id.to_string(),
                generation: generation.value(),
                request_id: request_id.clone(),
                action: serde_json::to_value(action).unwrap_or(serde_json::Value::Null),
                offers_allow_for_session: request.offers_allow_for_session,
                expires_at_ms: u64::try_from(request.expires_at_ms).unwrap_or(u64::MAX),
            };
            match serde_json::to_value(params) {
                Ok(params) => {
                    let _ = route.outbound.send(Frame::request(
                        route.id,
                        METHOD_APPROVAL_REQUEST,
                        Some(params),
                    ));
                }
                Err(error) => log::debug!("an approval could not be encoded: {error}"),
            }
        }
    }

    /// Sends `request` as `question/ask`, when the client takes questions.
    fn ask_question(
        &self,
        session_id: u64,
        turn_id: AgentTurnId,
        generation: AgentGeneration,
        request: &hanafubuki_agent::AgentUserInputRequest,
        only: Option<u64>,
    ) {
        let routes = self.routes.interaction(
            session_id,
            Interaction::Question(request.request_id.value()),
            only,
        );
        if routes.is_empty() {
            return;
        }
        if routes.iter().all(|route| !route.supported) {
            // A turn that cannot put its question to anyone is cancelled
            // rather than left waiting, as `exec` cancels its own.
            self.cancel(session_id, turn_id, generation);
            return;
        }
        let request_id = request.request_id.value().to_string();
        for route in routes {
            if !route.supported {
                continue;
            }
            let mut questions = request.questions.clone();
            if route.display_session.is_some() {
                let label = self.session_label(session_id);
                for question in &mut questions {
                    question.header = format!("Subagent {label}: {}", question.header);
                }
            }
            let params = QuestionAsked {
                display_session_id: route.display_session,
                session_id,
                turn_id: turn_id.to_string(),
                generation: generation.value(),
                request_id: request_id.clone(),
                questions: serde_json::to_value(questions).unwrap_or(serde_json::Value::Null),
            };
            match serde_json::to_value(params) {
                Ok(params) => {
                    let _ = route.outbound.send(Frame::request(
                        route.id,
                        METHOD_QUESTION_ASK,
                        Some(params),
                    ));
                }
                Err(error) => log::debug!("a question could not be encoded: {error}"),
            }
        }
    }

    fn session_label(&self, session: u64) -> String {
        self.agent
            .snapshot(AgentSessionId::new(session))
            .ok()
            .and_then(|snapshot| snapshot.title)
            .map_or_else(|| session.to_string(), |title| title.value)
    }

    fn refuse(
        &self,
        session_id: u64,
        turn_id: AgentTurnId,
        generation: AgentGeneration,
        request: &hanafubuki_agent::ApprovalRequest,
    ) {
        if let Err(error) = self.agent.resolve_approval(
            AgentSessionId::new(session_id),
            turn_id,
            generation,
            request.request_id,
            hanafubuki_agent::ApprovalUserDecision::Deny,
        ) {
            log::debug!("an unanswered approval could not be refused: {error}");
        }
    }

    fn cancel(&self, session_id: u64, turn_id: AgentTurnId, generation: AgentGeneration) {
        let agent = self.agent.clone();
        let session = AgentSessionId::new(session_id);
        // The cancel is asynchronous and `emit` must not block: it runs on
        // the thread that committed the event.
        tokio::spawn(async move {
            if let Err(error) = agent.cancel_turn(session, turn_id, generation).await {
                log::debug!("a turn with no one to answer its question was not cancelled: {error}");
            }
        });
    }
}
