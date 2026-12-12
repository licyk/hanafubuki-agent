//! The peer's approvals, decided by the person at this interface.
//!
//! A peer's approval arrives at the plugin's `ApprovalDecider`, which the
//! connection's read loop awaits. This hands it to the app loop, shows it in
//! the overlay a local turn's approval uses, and gives the choice back down
//! the channel it waits on. The overlay is the interface's own: what is
//! different about a peer's is that it says whose command it is.

use std::collections::BTreeMap;
use std::sync::Arc;

use hanafubuki_agent_app_server_client::ApprovalRequest as PeerApproval;
use hanafubuki_agent_app_server_client::{ApprovalDecision, DecisionFuture};
use hanafubuki_agent_approval::ApprovalRequest;
use parking_lot::Mutex;
use tokio::sync::oneshot;

use crate::app_event::{AppEvent, AppEventSender};

/// A server can ask again under the same id after reconnecting. Only the
/// waiting future knows its wire destination. Never transfer a displayed
/// choice to another future, even for the same session and request.
pub(crate) struct Replies<T> {
    waiting: Mutex<BTreeMap<u64, oneshot::Sender<T>>>,
    next: std::sync::atomic::AtomicU64,
}

impl<T> Default for Replies<T> {
    fn default() -> Self {
        Self {
            waiting: Mutex::default(),
            next: std::sync::atomic::AtomicU64::new(super::backend::remote::REMOTE_ID_BASE),
        }
    }
}

struct Pending<'a, T>(&'a Replies<T>, u64);

impl<T> Drop for Pending<'_, T> {
    fn drop(&mut self) {
        self.0.waiting.lock().remove(&self.1);
    }
}

impl<T> Replies<T> {
    fn open(
        &self,
    ) -> (
        u64,
        impl std::future::Future<Output = Result<T, oneshot::error::RecvError>> + '_,
    ) {
        let id = self.next.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        let (tx, rx) = oneshot::channel();
        self.waiting.lock().insert(id, tx);
        let pending = Pending(self, id);
        (id, async move {
            let _pending = pending;
            rx.await
        })
    }

    pub(super) fn is_waiting(&self, shown: u64) -> bool {
        self.waiting.lock().contains_key(&shown)
    }

    /// An input already queued when a peer disconnected must not fall
    /// through to the active session's ordinary answer path.
    pub(super) fn issued(&self, shown: u64) -> bool {
        shown > super::backend::remote::REMOTE_ID_BASE
            && shown <= self.next.load(std::sync::atomic::Ordering::Relaxed)
    }

    fn send(&self, shown: u64, answer: T) -> bool {
        self.waiting
            .lock()
            .remove(&shown)
            .is_some_and(|tx| tx.send(answer).is_ok())
    }
}

pub(crate) type PeerApprovals = Replies<ApprovalDecision>;

impl PeerApprovals {
    /// Hands `request` to the person at `events` and waits for the choice.
    ///
    /// A request that cannot be shown is refused rather than granted: a
    /// session id that is not one of the peer's, or an approval this build
    /// cannot read, must not become permission for anything.
    pub(crate) fn ask(
        self: &Arc<Self>,
        events: &AppEventSender,
        request: &PeerApproval,
    ) -> DecisionFuture<'_> {
        let Some(session_id) = request
            .session_id
            .parse::<u64>()
            .ok()
            .and_then(|id| events.peer_session(id))
        else {
            return Box::pin(async { ApprovalDecision::Deny });
        };
        let Ok(action) = serde_json::from_value::<hanafubuki_agent_approval::ApprovalAction>(
            request.action.clone(),
        ) else {
            return Box::pin(async { ApprovalDecision::Deny });
        };
        let (shown, decision) = self.open();
        let session_id = request
            .display_session_id
            .and_then(|id| events.peer_session(id))
            .unwrap_or(session_id);
        events.send(AppEvent::AgentReply(
            crate::agent_bridge::AgentReply::PeerApproval {
                session_id,
                request: Box::new(ApprovalRequest {
                    request_id: hanafubuki_agent_approval::ApprovalRequestId::from_number(shown),
                    operation_id: request.request_id.clone(),
                    action,
                    requested_at_ms: 0,
                    expires_at_ms: u128::from(request.expires_at_ms),
                    offers_allow_for_session: request.offers_allow_for_session,
                }),
            },
        ));
        Box::pin(async move { decision.await.unwrap_or(ApprovalDecision::Deny) })
    }

    /// The person's `decision` on the approval shown as `shown`, when it is
    /// a peer's: `None` hands the answer to the local path, which is a
    /// different question.
    ///
    /// The plugin turns the decision into the peer's own answer, so nothing
    /// else is sent here; what comes back is whether the peer was still
    /// waiting for it.
    pub(crate) fn answer(
        &self,
        shown: u64,
        decision: hanafubuki_agent_approval::ApprovalUserDecision,
    ) -> Option<Option<crate::agent_bridge::TurnUpdate>> {
        if !self.issued(shown) {
            return None;
        }
        if self.send(shown, peer_decision(decision)) {
            return Some(None);
        }
        Some(Some(crate::agent_bridge::TurnUpdate::Notice(
            "the peer is no longer waiting for that approval".to_string(),
        )))
    }
}
/// The decider a peer's connection is given: every approval it asks for is
/// put to the person at this interface, and the choice goes back.
pub(crate) struct PeerDecider {
    pub(crate) approvals: Arc<PeerApprovals>,
    pub(crate) events: AppEventSender,
}

impl hanafubuki_agent_app_server_client::ApprovalDecider for PeerDecider {
    fn decide<'a>(&'a self, request: &'a PeerApproval) -> DecisionFuture<'a> {
        self.approvals.ask(&self.events, request)
    }
}

/// The answerer the same connection is composed with: every question the peer
/// asks is put to the person, and the answers go back.
pub(crate) struct PeerAnswerer {
    pub(crate) questions: Arc<PeerQuestions>,
    pub(crate) events: AppEventSender,
}

impl hanafubuki_agent_app_server_client::QuestionAnswerer for PeerAnswerer {
    fn answer<'a>(
        &'a self,
        request: &'a hanafubuki_agent_app_server_client::QuestionRequest,
    ) -> hanafubuki_agent_app_server_client::AnswerFuture<'a> {
        self.questions.ask(&self.events, request)
    }
}

#[cfg(test)]
mod tests;

/// What the interface shows for a peer's approval shown in the overlay a
/// local turn's uses. The one thing about it a person has to know is that it
/// is another machine's command, so the label goes into the summary — the
/// public `ApprovalRequest` carries no field for it, and it serves local and
/// peer alike.
pub(crate) fn show(
    shown_session: Option<hanafubuki_agent_session_types::AgentSessionId>,
    label: String,
    session_id: hanafubuki_agent_session_types::AgentSessionId,
    mut request: ApprovalRequest,
) -> Option<crate::agent_bridge::TurnUpdate> {
    if Some(session_id) != shown_session {
        // A peer's approval for a session the interface is not showing: the
        // person cannot answer what they cannot see, and the peer waits for
        // its own timeout.
        return None;
    }
    request.action.summary = format!(
        "This is the peer's approval ({label}): {}",
        request.action.summary
    );
    Some(crate::agent_bridge::TurnUpdate::ApprovalRequested(request))
}

/// The peer's questions, answered by the person at this interface.
///
/// The mirror of [`PeerApprovals`]: the plugin's `QuestionAnswerer` hands
/// each question to the overlay the chat already uses for a local turn's,
/// and waits. Declaring that this client answers questions is safe only
/// because there is somebody to ask — a question nobody answers cancels the
/// whole turn on the peer, which is worse than not being asked at all.
pub(crate) type PeerQuestions = Replies<Vec<hanafubuki_agent_session_types::AgentUserInputAnswer>>;

impl PeerQuestions {
    /// Hands `request` to the person at `events` and waits for the answers.
    ///
    /// The questions travel as the peer wrote them: the overlay reads the
    /// same shape a local turn's request carries, so nothing is translated
    /// on the way in. What comes back is one answer per question, in the
    /// shape the plugin sends back.
    pub(crate) fn ask(
        self: &Arc<Self>,
        events: &AppEventSender,
        request: &hanafubuki_agent_app_server_client::QuestionRequest,
    ) -> hanafubuki_agent_app_server_client::AnswerFuture<'_> {
        let Some(session_id) = request
            .session_id
            .parse::<u64>()
            .ok()
            .and_then(|id| events.peer_session(id))
        else {
            return Box::pin(async {
                hanafubuki_agent_app_server_client::QuestionOutcome::Cancelled
            });
        };
        let Ok(questions) = serde_json::from_value::<
            Vec<hanafubuki_agent_session_types::AgentUserInputQuestion>,
        >(request.questions.clone()) else {
            // A question this build cannot read is dismissed, never answered
            // with something the person did not say.
            return Box::pin(async {
                hanafubuki_agent_app_server_client::QuestionOutcome::Cancelled
            });
        };
        let (shown, answers) = self.open();
        let session_id = request
            .display_session_id
            .and_then(|id| events.peer_session(id))
            .unwrap_or(session_id);
        events.send(AppEvent::AgentReply(
            crate::agent_bridge::AgentReply::PeerQuestion {
                session_id,
                request: Box::new(hanafubuki_agent_session_types::AgentUserInputRequest {
                    request_id: hanafubuki_agent_session_types::AgentUserInputRequestId::new(shown),
                    call_id: request.request_id.clone(),
                    questions,
                    is_blocking: true,
                    requested_at: 0,
                }),
            },
        ));
        Box::pin(async move {
            match answers.await {
                Ok(answers) => hanafubuki_agent_app_server_client::QuestionOutcome::Answered(
                    serde_json::to_value(answers).unwrap_or(serde_json::Value::Null),
                ),
                Err(_) => hanafubuki_agent_app_server_client::QuestionOutcome::Cancelled,
            }
        })
    }

    /// The overlay answers every question of the request it showed; the
    /// peer's slot takes them, and what comes back is whether the peer was
    /// still waiting.
    pub(crate) fn answer(
        &self,
        shown: u64,
        answers: Vec<hanafubuki_agent_session_types::AgentUserInputAnswer>,
    ) -> Option<crate::agent_bridge::TurnUpdate> {
        if self.send(shown, answers) {
            None
        } else {
            Some(crate::agent_bridge::TurnUpdate::Notice(
                "the peer is no longer waiting for that question".to_string(),
            ))
        }
    }
}

/// What the interface shows for a peer's question, in the overlay a local
/// turn's question uses. A question for a session the interface is not
/// showing is dropped: the peer's own countdown answers it, which is what a
/// question nobody is looking at gets.
pub(crate) fn show_question(
    shown_session: Option<hanafubuki_agent_session_types::AgentSessionId>,
    session_id: hanafubuki_agent_session_types::AgentSessionId,
    request: hanafubuki_agent_session_types::AgentUserInputRequest,
) -> Option<crate::agent_bridge::TurnUpdate> {
    if Some(session_id) != shown_session {
        return None;
    }
    Some(crate::agent_bridge::TurnUpdate::UserInputRequested(request))
}

/// The plugin's decision for the person's choice: a different vocabulary
/// because the two cross a protocol boundary.
pub(crate) fn peer_decision(
    decision: hanafubuki_agent_approval::ApprovalUserDecision,
) -> hanafubuki_agent_app_server_client::ApprovalDecision {
    use hanafubuki_agent_approval::ApprovalUserDecision;
    match decision {
        ApprovalUserDecision::AllowOnce => {
            hanafubuki_agent_app_server_client::ApprovalDecision::AllowOnce
        }
        ApprovalUserDecision::AllowForSession => {
            hanafubuki_agent_app_server_client::ApprovalDecision::AllowForSession
        }
        ApprovalUserDecision::Deny => hanafubuki_agent_app_server_client::ApprovalDecision::Deny,
    }
}

impl super::AgentBridge {
    pub(crate) fn bind_requests(
        &mut self,
        approvals: Arc<PeerApprovals>,
        questions: Arc<PeerQuestions>,
    ) {
        self.peer_approvals = approvals;
        self.peer_questions = questions;
    }
}
