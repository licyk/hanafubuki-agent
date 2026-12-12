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
        display_session_id: None,
        expires_at_ms: 1000,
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
    assert!(approvals.send(shown, ApprovalDecision::AllowOnce));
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

#[tokio::test]
async fn approvals_with_identical_server_ids_reach_only_their_own_connection() {
    use crate::agent_bridge::{
        backend::{AgentBackend, Remote},
        AgentReply,
    };
    let (tx, rx) = channel();
    let sender = AppEventSender::new(tx);
    let approvals = Arc::new(PeerApprovals::default());
    let make = || {
        Remote::interactive(
            Default::default(),
            approvals.clone(),
            Default::default(),
            sender.clone(),
        )
    };
    let first = make();
    let second = make();
    let asked = asked();
    let send = |remote: &Arc<Remote>| {
        let events = sender.for_peer(Arc::downgrade(remote));
        let answer = approvals.ask(&events, &asked);
        let AppEvent::Peer(origin, event) = rx.try_recv().unwrap() else {
            panic!("unscoped approval")
        };
        let expected: Arc<dyn AgentBackend> = remote.clone();
        assert!(Arc::ptr_eq(&origin, &expected));
        let AppEvent::AgentReply(AgentReply::PeerApproval {
            session_id,
            request,
        }) = *event
        else {
            panic!("expected approval")
        };
        assert_eq!(session_id, remote.local_id(7));
        assert!(show(
            Some(session_id),
            remote.label(),
            session_id,
            (*request).clone()
        )
        .is_some());
        (request.request_id.value(), answer)
    };
    let (withdrawn, pending) = send(&first);
    drop(pending);
    assert!(!approvals.is_waiting(withdrawn));
    let (one, first_answer) = send(&first);
    assert_ne!(one, withdrawn);
    assert!(matches!(
        approvals.answer(
            withdrawn,
            hanafubuki_agent_approval::ApprovalUserDecision::AllowOnce
        ),
        Some(Some(crate::agent_bridge::TurnUpdate::Notice(_)))
    ));
    assert!(approvals.is_waiting(one));
    let (two, second_answer) = send(&second);
    assert_ne!(one, two);
    approvals.send(two, ApprovalDecision::Deny);
    assert!(approvals.is_waiting(one));
    approvals.send(one, ApprovalDecision::AllowOnce);
    assert_eq!(first_answer.await, ApprovalDecision::AllowOnce);
    assert_eq!(second_answer.await, ApprovalDecision::Deny);
}

#[tokio::test]
async fn a_peer_receives_every_answer_to_a_multi_question_request() {
    let (tx, rx) = channel();
    let questions = Arc::new(super::PeerQuestions::default());
    let request = hanafubuki_agent::QuestionRequest {
        display_session_id: Some(9),
        request_id: "42".into(),
        session_id: "7".into(),
        questions: json!([
            {"id":"one","header":"one","question":"First?","options":[],"isOther":true},
            {"id":"two","header":"two","question":"Second?","options":[],"isOther":true}
        ]),
    };
    let events = AppEventSender::new(tx);
    let old = questions.ask(&events, &request);
    let AppEvent::AgentReply(crate::agent_bridge::AgentReply::PeerQuestion {
        request: first, ..
    }) = rx.try_recv().unwrap()
    else {
        panic!("missing first question")
    };
    let old_id = first.request_id.value();
    drop(old);
    let answer = questions.ask(&events, &request);
    assert!(!questions.is_waiting(old_id));
    assert!(questions.issued(old_id));
    assert!(matches!(
        questions.answer(old_id, Vec::new()),
        Some(crate::agent_bridge::TurnUpdate::Notice(_))
    ));
    let AppEvent::AgentReply(crate::agent_bridge::AgentReply::PeerQuestion {
        request,
        session_id,
    }) = rx.try_recv().unwrap()
    else {
        panic!("expected a question")
    };
    assert_eq!(session_id.value(), 9);
    let answers = json!([
        {"questionId":"one","response":{"kind":"text","text":"first"}},
        {"questionId":"two","response":{"kind":"text","text":"second"}}
    ]);
    questions.answer(
        request.request_id.value(),
        serde_json::from_value(answers.clone()).unwrap(),
    );
    assert_eq!(
        answer.await,
        hanafubuki_agent::QuestionOutcome::Answered(answers)
    );
}
