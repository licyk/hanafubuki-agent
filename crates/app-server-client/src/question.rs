//! The peer's questions and who answers them. A question waits for a person,
//! so the answerer is asynchronous: the connection's read loop keeps serving
//! the peer while one is pending, which is what lets the peer withdraw it.

use std::collections::BTreeSet;
use std::future::Future;
use std::pin::Pin;

use parking_lot::Mutex;
use serde_json::Value;

/// What a question settled as.
#[derive(Clone, Debug, PartialEq)]
pub enum QuestionOutcome {
    /// A person answered. The payload is the peer's answer shape
    /// (`{ answers: [ { id, selected, custom? } ] }`), carried verbatim.
    Answered(Value),
    /// Nobody answered: the peer is told the question was dismissed, which
    /// never approves anything it was asked about.
    Cancelled,
}

/// A question the peer asked.
#[derive(Clone, Debug, PartialEq)]
pub struct QuestionRequest {
    pub display_session_id: Option<u64>,
    /// The peer's identity for this request, which its withdrawal names.
    pub request_id: String,
    pub session_id: String,
    /// The questions and their presentation intents as the peer wrote them.
    pub questions: Value,
}

/// What [`QuestionAnswerer::answer`] returns.
pub type AnswerFuture<'a> = Pin<Box<dyn Future<Output = QuestionOutcome> + Send + 'a>>;

/// Answers the questions the peer asks. The connection calls it once per
/// request and waits; an answer that arrives after the peer withdrew the
/// question is dropped rather than sent.
pub trait QuestionAnswerer: Send + Sync {
    /// The outcome for `request`.
    fn answer<'a>(&'a self, request: &'a QuestionRequest) -> AnswerFuture<'a>;

    /// Whether a person is there to answer. Declaring `true` without one is
    /// worse than declaring `false`: a question the peer cannot be answered
    /// cancels the whole turn, so a client with nobody to ask must say so.
    fn answers(&self) -> bool {
        true
    }
}

/// Dismisses every question. A client with no answerer composes this, so an
/// unattended one never answers on a person's behalf.
#[derive(Debug, Default)]
pub struct DismissAll;

impl QuestionAnswerer for DismissAll {
    fn answer<'a>(&'a self, _request: &'a QuestionRequest) -> AnswerFuture<'a> {
        Box::pin(async { QuestionOutcome::Cancelled })
    }

    /// Nobody is there: dismissing is this answerer's answer.
    fn answers(&self) -> bool {
        false
    }
}

/// The questions the peer is still waiting for, by its request id.
#[derive(Debug, Default)]
pub(crate) struct PendingQuestions {
    waiting: Mutex<BTreeSet<String>>,
}

impl PendingQuestions {
    /// Records that the peer now waits for `request_id`.
    pub(crate) fn open(&self, request_id: &str) {
        self.waiting.lock().insert(request_id.to_string());
    }

    /// Stops waiting for `request_id`; true when the peer was still waiting,
    /// so the caller's answer is the one it accepts.
    pub(crate) fn close(&self, request_id: &str) -> bool {
        self.waiting.lock().remove(request_id)
    }

    /// Stops waiting for every question.
    pub(crate) fn clear(&self) {
        self.waiting.lock().clear();
    }
}
