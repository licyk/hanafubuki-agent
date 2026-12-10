//! The peer's approvals: what a person decides comes back as the plugin's
//! decision, and what cannot be shown is refused rather than granted.

use std::sync::mpsc::channel;
use std::sync::Arc;

use hanafubuki_agent::{ApprovalDecider, ApprovalDecision};
use hanafubuki_agent_app_server_client::ApprovalRequest as PeerApproval;
use serde_json::json;

use super::{show, PeerApprovals, PeerDecider};
use crate::app_event::{AppEvent, AppEventSender};

/// The action a command's approval carries, as the kernel makes it.
fn real_action() -> hanafubuki_agent::ApprovalAction {
    serde_json::from_value(serde_json::json!({
        "kind": "command_execution",
        "risk": "medium",
        "origin": { "type": "model" },
        "summary": "Run `ls`",
        "digest": "0".repeat(64),
        "details": null,
    }))
    .expect("the action a command's approval carries")
}

/// A peer's approval of a command, as the app server sends it.
fn asked() -> PeerApproval {
    PeerApproval {
        session_id: "7".to_string(),
        turn_id: "3".to_string(),
        generation: 1,
        request_id: "42".to_string(),
        // A real action, serialised: hand-written JSON would drift from the
        // shape the server actually sends. The server sends
        // `serde_json::to_value(&request.action)` of the kernel's own action.
        action: serde_json::to_value(real_action()).unwrap(),
        offers_allow_for_session: false,
    }
}

#[tokio::test]
async fn the_persons_choice_is_what_the_peer_is_answered() {
    let (sender, events) = channel();
    let approvals = Arc::new(PeerApprovals::default());
    let decider = PeerDecider {
        approvals: approvals.clone(),
        events: AppEventSender::new(sender),
    };
    // Asked, the decision waits: it is the person's. The future is driven on
    // its own task, as the connection drives it.
    let asked = asked();
    let deciding = tokio::spawn(async move { decider.decide(&asked).await });
    // The decision future puts the request to the interface when it is first
    // polled, which the task does; wait for that rather than for a moment.
    tokio::time::sleep(std::time::Duration::from_millis(50)).await;

    // The request reached the interface, under an id it made, saying whose
    // command it is.
    let shown = loop {
        // The task puts the request to the interface once it is polled, so
        // the wait is a yield rather than a spin.
        let Ok(event) = events.recv_timeout(std::time::Duration::from_secs(5)) else {
            panic!("the request reached the interface");
        };
        if let AppEvent::AgentReply(crate::agent_bridge::AgentReply::PeerApproval {
            session_id,
            request,
        }) = event
        {
            assert_eq!(session_id.value(), 7);
            break request.request_id.value();
        }
    };
    assert!(approvals.is_waiting(shown));

    // The person allows it once, and that is the answer.
    assert!(approvals.decide(shown, ApprovalDecision::AllowOnce));
    assert_eq!(
        deciding.await.expect("the decision was driven"),
        ApprovalDecision::AllowOnce,
        "the choice the person made is the one the peer receives"
    );
    assert!(!approvals.is_waiting(shown), "it is answered once");
}

#[tokio::test]
async fn an_approval_that_cannot_be_shown_is_refused() {
    let (sender, events) = channel();
    let approvals = Arc::new(PeerApprovals::default());
    let decider = PeerDecider {
        approvals,
        events: AppEventSender::new(sender),
    };

    // An action this build cannot read must not become permission.
    let mut unreadable = asked();
    unreadable.action = json!({ "not": "an action" });
    assert_eq!(decider.decide(&unreadable).await, ApprovalDecision::Deny);

    // Nor must one naming something other than the peer's session.
    let mut elsewhere = asked();
    elsewhere.session_id = "not-a-session".to_string();
    assert_eq!(decider.decide(&elsewhere).await, ApprovalDecision::Deny);

    assert!(
        events.try_recv().is_err(),
        "nothing was put to the person that could not be answered"
    );
}

/// The overlay a peer's approval lands in names the machine it came from:
/// a person approving a command has to know it is another machine's.
#[test]
fn a_peers_approval_is_labelled_and_only_for_the_session_shown() {
    let session = hanafubuki_agent::AgentSessionId::new(7);
    let request = hanafubuki_agent::ApprovalRequest {
        request_id: hanafubuki_agent::ApprovalRequestId::from_number(1),
        operation_id: "42".to_string(),
        action: real_action(),
        requested_at_ms: 0,
        expires_at_ms: 0,
        offers_allow_for_session: false,
    };

    // Shown for the session the interface is on, the summary says whose it
    // is and keeps what would run.
    let update = show(
        Some(session),
        "remote ws://127.0.0.1:8788".to_string(),
        session,
        request.clone(),
    )
    .expect("an approval for the shown session is shown");
    let crate::agent_bridge::TurnUpdate::ApprovalRequested(shown) = update else {
        panic!("it is an approval request: {update:?}");
    };
    assert!(
        shown.action.summary.contains("This is the peer's approval"),
        "{}",
        shown.action.summary
    );
    assert!(
        shown.action.summary.contains("remote ws://127.0.0.1:8788"),
        "{}",
        shown.action.summary
    );
    assert!(
        shown.action.summary.contains("Run `ls`"),
        "what it would run is kept: {}",
        shown.action.summary
    );

    // For any other session there is nothing to put to the person.
    assert!(show(
        Some(hanafubuki_agent::AgentSessionId::new(8)),
        "local".to_string(),
        session,
        request,
    )
    .is_none());
}
