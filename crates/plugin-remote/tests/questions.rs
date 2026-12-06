//! The peer's questions: what a configured answerer answers, what an
//! unconfigured one dismisses, and what a withdrawal makes late.

mod support;

use std::sync::Arc;
use std::time::Duration;

use hanafubuki_agent_contracts::CancellationToken;
use hanafubuki_agent_plugin_remote::{
    AnswerFuture, ApprovalDecider, ApprovalOutcome, ApprovalRequest, DismissAll, QuestionAnswerer,
    QuestionOutcome, QuestionRequest, RemoteAgentService, RemoteConfig, RemoteEvent,
};
use parking_lot::Mutex;
use serde_json::{json, Value};
use tokio::sync::oneshot;

/// Grants nothing: these tests are about questions.
struct Rejecting;

impl ApprovalDecider for Rejecting {
    fn decide(&self, _request: &ApprovalRequest) -> ApprovalOutcome {
        ApprovalOutcome::Rejected
    }
}

/// Answers as soon as the test lets it, recording what it was asked.
struct Manual {
    release: Mutex<Option<oneshot::Receiver<QuestionOutcome>>>,
    asked: Arc<Mutex<Vec<QuestionRequest>>>,
}

impl QuestionAnswerer for Manual {
    fn answer<'a>(&'a self, request: &'a QuestionRequest) -> AnswerFuture<'a> {
        self.asked.lock().push(request.clone());
        let release = self.release.lock().take();
        Box::pin(async move {
            match release {
                Some(release) => release.await.unwrap_or(QuestionOutcome::Cancelled),
                None => QuestionOutcome::Cancelled,
            }
        })
    }
}

fn config(address: std::net::SocketAddr) -> RemoteConfig {
    RemoteConfig {
        url: format!("ws://{address}/sdk"),
        cwd: "/work".to_string(),
        provider: "deepseek".to_string(),
        model: "deepseek-chat".to_string(),
        user_questions: true,
        request_timeout_seconds: 10,
        ..RemoteConfig::default()
    }
}

fn manual() -> (
    Arc<Manual>,
    oneshot::Sender<QuestionOutcome>,
    Arc<Mutex<Vec<QuestionRequest>>>,
) {
    let (release, awaiting) = oneshot::channel();
    let asked = Arc::new(Mutex::new(Vec::new()));
    (
        Arc::new(Manual {
            release: Mutex::new(Some(awaiting)),
            asked: asked.clone(),
        }),
        release,
        asked,
    )
}

fn questions() -> Value {
    json!([{
        "id": "plan",
        "question": "Ship it?",
        "header": "Plan review",
        "options": [{ "label": "Yes" }, { "label": "No" }],
        "intent": { "kind": "plan-review", "approve": "Yes" },
    }])
}

#[tokio::test]
async fn a_configured_answerer_answers_the_question_it_is_asked() {
    let (address, script) = support::start_peer().await;
    let (answerer, release, asked) = manual();
    let client = RemoteAgentService::new(
        config(address),
        Arc::new(Rejecting),
        answerer,
        CancellationToken::default(),
    );
    client.connect().await.expect("the peer is reached");

    script.ask("question-1", "session-1", questions()).await;
    let answer = json!({ "answers": [{ "id": "plan", "selected": ["Yes"] }] });
    release
        .send(QuestionOutcome::Answered(answer.clone()))
        .expect("the answerer is still waiting");

    assert_eq!(
        answer_to(&script, support::QUESTION_REQUEST_ID).await,
        answer
    );
    let asked = asked.lock().clone();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].request_id, "question-1");
    assert_eq!(asked[0].session_id, "session-1");
    assert_eq!(asked[0].questions, questions());
}

#[tokio::test]
async fn a_question_with_no_answerer_is_dismissed_rather_than_answered() {
    let (address, script) = support::start_peer().await;
    let client = RemoteAgentService::new(
        config(address),
        Arc::new(Rejecting),
        Arc::new(DismissAll),
        CancellationToken::default(),
    );
    client.connect().await.expect("the peer is reached");

    script.ask("question-1", "session-1", questions()).await;

    assert_eq!(
        answer_to(&script, support::QUESTION_REQUEST_ID).await,
        json!({ "cancelled": true })
    );
}

#[tokio::test]
async fn an_answer_that_arrives_after_the_peer_withdrew_is_not_sent() {
    let (address, script) = support::start_peer().await;
    let (answerer, release, _asked) = manual();
    let client = RemoteAgentService::new(
        config(address),
        Arc::new(Rejecting),
        answerer,
        CancellationToken::default(),
    );
    client.connect().await.expect("the peer is reached");
    let mut events = client.subscribe().expect("a subscription");

    script.ask("question-1", "session-1", questions()).await;
    script.withdraw("question-1", "session-1").await;

    let event = tokio::time::timeout(Duration::from_secs(5), events.recv())
        .await
        .expect("the withdrawal arrives")
        .expect("the stream is open");
    assert_eq!(
        event,
        RemoteEvent::UserQuestionCancelled {
            request_id: "question-1".to_string(),
            session_id: Some("session-1".to_string()),
        }
    );

    release
        .send(QuestionOutcome::Answered(json!({
            "answers": [{ "id": "plan", "selected": ["Yes"] }],
        })))
        .expect("the answerer is still waiting");
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(
        script.answer_to(support::QUESTION_REQUEST_ID),
        None,
        "a withdrawn question accepts no answer"
    );
}

#[tokio::test]
async fn the_questions_capability_follows_its_configuration() {
    let (asking, asking_script) = support::start_peer().await;
    RemoteAgentService::rejecting(config(asking), CancellationToken::default())
        .connect()
        .await
        .expect("the peer is reached");
    assert_eq!(
        asking_script.params_of("initialize").expect("initialize")["capabilities"]["userQuestions"],
        true
    );

    let (silent, silent_script) = support::start_peer().await;
    RemoteAgentService::rejecting(
        RemoteConfig {
            user_questions: false,
            ..config(silent)
        },
        CancellationToken::default(),
    )
    .connect()
    .await
    .expect("the peer is reached");
    assert_eq!(
        silent_script.params_of("initialize").expect("initialize")["capabilities"]["userQuestions"],
        false
    );
}

/// The client's answer to the peer request published under `id`.
async fn answer_to(script: &support::Script, id: u64) -> Value {
    for _ in 0..500 {
        if let Some(answer) = script.answer_to(id) {
            return answer;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the client never answered the peer request {id}");
}
