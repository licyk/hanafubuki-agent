//! The peer's approvals, decided by the person at this interface.
//!
//! A peer's approval arrives at the plugin's `ApprovalDecider`, which the
//! connection's read loop awaits. This hands it to the app loop, shows it in
//! the overlay a local turn's approval uses, and gives the choice back down
//! the channel it waits on. The overlay is the interface's own: what is
//! different about a peer's is that it says whose command it is.

use std::collections::BTreeMap;
use std::sync::Arc;

use hanafubuki_agent::{ApprovalDecision, ApprovalRequest, DecisionFuture};
use hanafubuki_agent_plugin_remote::ApprovalRequest as PeerApproval;
use parking_lot::Mutex;
use tokio::sync::oneshot;

use crate::app_event::{AppEvent, AppEventSender};

/// An approval the peer asked for, waiting for the person.
struct Waiting {
    sender: oneshot::Sender<ApprovalDecision>,
}

/// The peer's approvals, by the id the interface shows them under.
#[derive(Default)]
pub(crate) struct PeerApprovals {
    waiting: Mutex<BTreeMap<u64, Waiting>>,
    /// The peer's own request id for each id shown here, so an answer names
    /// the request the peer waits on. The two numberings are kept apart
    /// rather than converted: the peer's ids are strings it chose.
    peers: Mutex<BTreeMap<u64, String>>,
    next: Mutex<u64>,
}

impl PeerApprovals {
    /// The id this interface shows the peer's `request_id` under.
    pub(crate) fn local_request_id(&self, request_id: &str) -> u64 {
        let mut peers = self.peers.lock();
        if let Some((shown, _)) = peers.iter().find(|(_, peer)| *peer == request_id) {
            return *shown;
        }
        let mut next = self.next.lock();
        *next += 1;
        let shown = *next;
        peers.insert(shown, request_id.to_string());
        shown
    }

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
        let Ok(session_id) = request.session_id.parse::<u64>() else {
            return Box::pin(async { ApprovalDecision::Deny });
        };
        let Ok(action) =
            serde_json::from_value::<hanafubuki_agent::ApprovalAction>(request.action.clone())
        else {
            return Box::pin(async { ApprovalDecision::Deny });
        };
        let shown = self.local_request_id(&request.request_id);
        let (sender, decision) = oneshot::channel();
        self.waiting.lock().insert(shown, Waiting { sender });
        events.send(AppEvent::AgentReply(
            crate::agent_bridge::AgentReply::PeerApproval {
                session_id: hanafubuki_agent::AgentSessionId::new(session_id),
                request: Box::new(ApprovalRequest {
                    request_id: hanafubuki_agent::ApprovalRequestId::from_number(shown),
                    operation_id: request.request_id.clone(),
                    action,
                    requested_at_ms: 0,
                    expires_at_ms: 0,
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
        decision: hanafubuki_agent::ApprovalUserDecision,
    ) -> Option<Option<crate::agent_bridge::TurnUpdate>> {
        if !self.is_waiting(shown) {
            return None;
        }
        let Some(_) = self.peers.lock().get(&shown) else {
            return None;
        };
        if self.decide(shown, peer_decision(decision)) {
            return Some(None);
        }
        Some(Some(crate::agent_bridge::TurnUpdate::Notice(
            "the peer is no longer waiting for that approval".to_string(),
        )))
    }

    /// Whether the approval shown as `shown` is the peer's and still waits.
    pub(crate) fn is_waiting(&self, shown: u64) -> bool {
        self.waiting.lock().contains_key(&shown)
    }

    /// Gives the person's `decision` to the approval shown as `shown`.
    /// `false` when nothing of that id waits, so a repeated answer changes
    /// nothing.
    pub(crate) fn decide(&self, shown: u64, decision: ApprovalDecision) -> bool {
        match self.waiting.lock().remove(&shown) {
            Some(waiting) => waiting.sender.send(decision).is_ok(),
            None => false,
        }
    }
}
/// The decider a peer's connection is given: every approval it asks for is
/// put to the person at this interface, and the choice goes back.
pub(crate) struct PeerDecider {
    pub(crate) approvals: Arc<PeerApprovals>,
    pub(crate) events: AppEventSender,
}

impl hanafubuki_agent::ApprovalDecider for PeerDecider {
    fn decide<'a>(&'a self, request: &'a PeerApproval) -> DecisionFuture<'a> {
        self.approvals.ask(&self.events, request)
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
    shown_session: Option<hanafubuki_agent::AgentSessionId>,
    label: String,
    session_id: hanafubuki_agent::AgentSessionId,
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

/// The plugin's decision for the person's choice: a different vocabulary
/// because the two cross a protocol boundary.
pub(crate) fn peer_decision(
    decision: hanafubuki_agent::ApprovalUserDecision,
) -> hanafubuki_agent::ApprovalDecision {
    use hanafubuki_agent::ApprovalUserDecision;
    match decision {
        ApprovalUserDecision::AllowOnce => hanafubuki_agent::ApprovalDecision::AllowOnce,
        ApprovalUserDecision::AllowForSession => {
            hanafubuki_agent::ApprovalDecision::AllowForSession
        }
        ApprovalUserDecision::Deny => hanafubuki_agent::ApprovalDecision::Deny,
    }
}
