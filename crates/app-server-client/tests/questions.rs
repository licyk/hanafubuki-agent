//! The server's questions: what a configured answerer answers, what an
//! unconfigured one dismisses, and that a second answer is never sent.

mod support;

use std::sync::Arc;
use std::time::Duration;

use hanafubuki_agent_app_server_client::{
    AnswerFuture, ApprovalDecider, ApprovalDecision, ApprovalRequest, DecisionFuture, DismissAll,
    QuestionAnswerer, QuestionOutcome, QuestionRequest, RemoteAgentService, RemoteConfig,
};
use hanafubuki_agent_foundation::cancellation::CancellationToken;
use parking_lot::Mutex;
use serde_json::{json, Value};
use tokio::sync::oneshot;

/// Grants nothing: these tests are about questions.
struct Rejecting;

impl ApprovalDecider for Rejecting {
    fn decide<'a>(&'a self, _request: &'a ApprovalRequest) -> DecisionFuture<'a> {
        Box::pin(async { ApprovalDecision::Deny })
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
        provider: "deepseek".to_string(),
        model: "deepseek-chat".to_string(),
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

    script.ask("question-1", 1, questions()).await;
    let answer = json!({ "answers": [{ "id": "plan", "selected": ["Yes"] }] });
    release
        .send(QuestionOutcome::Answered(answer.clone()))
        .expect("the answerer is still waiting");

    assert_eq!(answer_to(&script).await["answers"], answer);
    let asked = asked.lock().clone();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].request_id, "question-1");
    assert_eq!(asked[0].session_id, "1");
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

    script.ask("question-1", 1, questions()).await;

    assert_eq!(answer_to(&script).await["cancelled"], true);
}

#[tokio::test]
async fn a_question_is_answered_once_and_never_twice() {
    let (address, script) = support::start_peer().await;
    let (answerer, release, _asked) = manual();
    let client = RemoteAgentService::new(
        config(address),
        Arc::new(Rejecting),
        answerer,
        CancellationToken::default(),
    );
    client.connect().await.expect("the peer is reached");

    script.ask("question-1", 1, questions()).await;
    release
        .send(QuestionOutcome::Answered(json!({
            "answers": [{ "id": "plan", "selected": ["Yes"] }],
        })))
        .expect("the answerer is still waiting");
    assert_eq!(answer_to(&script).await["cancelled"], false);

    // The answer settled the request; a second one would settle a question
    // the server no longer waits for.
    tokio::time::sleep(Duration::from_millis(200)).await;
    let answers: Vec<_> = script
        .received()
        .into_iter()
        .filter(|frame| frame.get("method").and_then(Value::as_str) == Some("question/answer"))
        .collect();
    assert_eq!(answers.len(), 1, "one question, one answer");
}

#[tokio::test]
async fn stopping_the_connection_releases_the_pending_answerer() {
    let (address, script) = support::start_peer().await;
    let (answerer, mut release, asked) = manual();
    let client = RemoteAgentService::new(
        config(address),
        Arc::new(Rejecting),
        answerer,
        CancellationToken::default(),
    );
    client.connect().await.unwrap();
    script.ask("question-1", 1, questions()).await;
    tokio::time::timeout(Duration::from_secs(5), async {
        while asked.lock().is_empty() {
            tokio::task::yield_now().await;
        }
        client.stop();
        release.closed().await;
    })
    .await
    .expect("a stopped client must not leave its answerer waiting");
    assert!(script.params_of("question/answer").is_none());
}

#[tokio::test]
async fn the_questions_capability_follows_who_answers() {
    // `rejecting` composes `DismissAll`, which has nobody behind it: the
    // client says it does not answer, so the peer cancels rather than
    // asking — the choice that costs the turn, and a true statement.
    let (silent, silent_script) = support::start_peer().await;
    RemoteAgentService::rejecting(config(silent), CancellationToken::default())
        .connect()
        .await
        .expect("the peer is reached");
    assert_eq!(
        silent_script.params_of("initialize").expect("initialize")["capabilities"]["userQuestions"],
        false
    );

    // A service given a real answerer says it answers.
    let (asking, asking_script) = support::start_peer().await;
    let (answerer, _release, _asked) = manual();
    RemoteAgentService::new(
        config(asking),
        Arc::new(Rejecting),
        answerer,
        CancellationToken::default(),
    )
    .connect()
    .await
    .expect("the peer is reached");
    assert_eq!(
        asking_script.params_of("initialize").expect("initialize")["capabilities"]["userQuestions"],
        true
    );
}

/// The params of the client's answer to a question, once it settles.
async fn answer_to(script: &support::Script) -> Value {
    for _ in 0..500 {
        if let Some(params) = script.params_of("question/answer") {
            return params;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("the client never answered the question");
}
