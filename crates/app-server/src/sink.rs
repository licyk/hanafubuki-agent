//! Where a turn's events go: as `session.event` notifications on the
//! connection that started it.
//!
//! `emit` runs on whatever thread committed the event, so it only formats
//! and hands the frame to a writer task; it never waits for the socket.

use std::sync::Arc;

use hanafubuki_agent::{AgentEvent, AgentEventKind, AgentEventSink};
use hanafubuki_agent_app_server_protocol::frame::Frame;
use hanafubuki_agent_app_server_protocol::frame::RequestId;
use hanafubuki_agent_app_server_protocol::method::{
    METHOD_APPROVAL_REQUEST, METHOD_QUESTION_ASK, METHOD_SESSION_EVENT, METHOD_SESSION_STATUS,
};
use hanafubuki_agent_app_server_protocol::payload::ClientCapabilities;
use hanafubuki_agent_app_server_protocol::payload::{
    ApprovalRequest as ApprovalRequestParams, QuestionAsked, SessionEventParams, SessionStatus,
    SessionStatusParams,
};
use parking_lot::Mutex;
use tokio::sync::mpsc::UnboundedSender;

/// Forwards a turn's events to one connection. A turn's end also reports the
/// session idle, so a client that only follows statuses knows when to stop
/// waiting.
pub struct EventForwarder {
    /// Where each session's events go *now*. A turn outlives the connection
    /// that started it, so this cannot be that connection's channel: a client
    /// that reconnects and takes the session over is where the rest of the
    /// turn belongs.
    routes: Arc<super::Routes>,
    sessions: Arc<super::Sessions>,
    pending: Arc<super::Pending>,
    capabilities: Arc<Mutex<ClientCapabilities>>,
    /// What settles an approval or a question the client will not answer.
    agent: Arc<hanafubuki_agent::AgentApplicationService>,
    /// The ids this server gives its own outgoing requests.
    next_request: Arc<Mutex<i64>>,
}

impl EventForwarder {
    pub fn new(
        routes: Arc<super::Routes>,
        sessions: Arc<super::Sessions>,
        pending: Arc<super::Pending>,
        capabilities: Arc<Mutex<ClientCapabilities>>,
        agent: Arc<hanafubuki_agent::AgentApplicationService>,
    ) -> Arc<Self> {
        Arc::new(Self {
            routes,
            sessions,
            pending,
            capabilities,
            agent,
            next_request: Arc::new(Mutex::new(0)),
        })
    }

    /// This session's outbound, wherever it goes now.
    ///
    /// Not restricted to `self.connection`: a turn outlives the connection
    /// that started it, so its sink must be able to reach the connection that
    /// has taken the session over. What keeps two connections apart is the
    /// table — a session has one route — not this check.
    fn outbound_of(&self, session_id: u64) -> Option<UnboundedSender<Frame>> {
        self.routes.route(session_id).map(|(outbound, _)| outbound)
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
                self.ask_approval(session_id, &event, request);
                return;
            }
            AgentEventKind::UserInputRequested { request } => {
                self.ask_question(session_id, &event, request);
                return;
            }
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
        // No connection holds the session, so there is nobody to tell. The
        // history store keeps the event, and whoever takes the session over is
        // handed it by `session/resume`.
        let Some(outbound) = self.outbound_of(session_id) else {
            if ended {
                self.sessions.idle(session_id);
            }
            return;
        };
        match params.map(|params| Frame::notification(METHOD_SESSION_EVENT, Some(params))) {
            Ok(frame) => {
                if outbound.send(frame).is_err() {
                    // The connection is gone; the turn's own end still
                    // reaches the history store, which is authoritative.
                    return;
                }
            }
            Err(error) => {
                log::debug!("an event could not be encoded for the client: {error}");
                return;
            }
        }
        if ended {
            self.sessions.idle(session_id);
            let status = SessionStatusParams {
                session_id,
                status: SessionStatus::Idle,
            };
            if let Ok(params) = serde_json::to_value(status) {
                let _ = outbound.send(Frame::notification(METHOD_SESSION_STATUS, Some(params)));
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
        event: &AgentEvent,
        request: &hanafubuki_agent::ApprovalRequest,
    ) {
        if !self.capabilities.lock().approval_requests {
            // Fail closed, and now: a client that will not answer must not
            // hold the turn until the approval times out.
            self.refuse(session_id, event, request);
            return;
        }
        let request_id = request.request_id.value().to_string();
        if self.pending.approval(&request_id).is_none() {
            return;
        }
        let params = ApprovalRequestParams {
            session_id,
            turn_id: event.turn_id.map(|id| id.to_string()).unwrap_or_default(),
            generation: event.generation.value(),
            request_id,
            action: serde_json::to_value(&request.action).unwrap_or(serde_json::Value::Null),
            offers_allow_for_session: request.offers_allow_for_session,
            expires_at_ms: u64::try_from(request.expires_at_ms).unwrap_or(u64::MAX),
        };
        let Some(outbound) = self.outbound_of(session_id) else {
            return;
        };
        let id = self.next_id();
        match serde_json::to_value(params) {
            Ok(params) => {
                let _ = outbound.send(Frame::request(id, METHOD_APPROVAL_REQUEST, Some(params)));
            }
            Err(error) => log::debug!("an approval could not be encoded: {error}"),
        }
    }

    /// Sends `request` as `question/ask`, when the client takes questions.
    fn ask_question(
        &self,
        session_id: u64,
        event: &AgentEvent,
        request: &hanafubuki_agent::AgentUserInputRequest,
    ) {
        if !self.capabilities.lock().user_questions {
            // A turn that cannot put its question to anyone is cancelled
            // rather than left waiting, as `exec` cancels its own.
            self.cancel(session_id, event);
            return;
        }
        let request_id = request.request_id.value().to_string();
        if self.pending.question(&request_id).is_none() {
            return;
        }
        let params = QuestionAsked {
            session_id,
            turn_id: event.turn_id.map(|id| id.to_string()).unwrap_or_default(),
            generation: event.generation.value(),
            request_id,
            questions: serde_json::to_value(&request.questions).unwrap_or(serde_json::Value::Null),
        };
        let Some(outbound) = self.outbound_of(session_id) else {
            return;
        };
        let id = self.next_id();
        match serde_json::to_value(params) {
            Ok(params) => {
                let _ = outbound.send(Frame::request(id, METHOD_QUESTION_ASK, Some(params)));
            }
            Err(error) => log::debug!("a question could not be encoded: {error}"),
        }
    }

    /// The id of a request this server makes. The server's own ids are
    /// negative, so they never meet the client's, which start at one.
    fn next_id(&self) -> RequestId {
        let mut next = self.next_request.lock();
        *next += 1;
        RequestId::Number(-*next)
    }

    fn refuse(
        &self,
        session_id: u64,
        event: &AgentEvent,
        request: &hanafubuki_agent::ApprovalRequest,
    ) {
        let Some(turn_id) = event.turn_id else {
            return;
        };
        if let Err(error) = self.agent.resolve_approval(
            hanafubuki_agent::AgentSessionId::new(session_id),
            turn_id,
            event.generation,
            request.request_id,
            hanafubuki_agent::ApprovalUserDecision::Deny,
        ) {
            log::debug!("an unanswered approval could not be refused: {error}");
        }
    }

    fn cancel(&self, session_id: u64, event: &AgentEvent) {
        let Some(turn_id) = event.turn_id else {
            return;
        };
        let agent = self.agent.clone();
        let generation = event.generation;
        let session = hanafubuki_agent::AgentSessionId::new(session_id);
        // The cancel is asynchronous and `emit` must not block: it runs on
        // the thread that committed the event.
        tokio::spawn(async move {
            if let Err(error) = agent.cancel_turn(session, turn_id, generation).await {
                log::debug!("a turn with no one to answer its question was not cancelled: {error}");
            }
        });
    }
}
