//! The approvals and questions waiting for the client's answer.
//!
//! Each is one request the server sends and one answer it takes. An answer
//! that arrives after the request was closed (the turn was cancelled, the
//! approval timed out, the connection went) is dropped: the kernel has
//! already settled it, and a late answer must not settle a second one.

use std::collections::BTreeMap;

use hanafubuki_agent_app_server_protocol::payload::{ApprovalDecision, QuestionAnswer};
use parking_lot::Mutex;
use tokio::sync::oneshot;

/// What a client answered a question with.
#[derive(Clone, Debug, PartialEq)]
pub enum Answered {
    Answers(serde_json::Value),
    Cancelled,
}

/// The requests one connection is waiting on.
#[derive(Default)]
pub struct Pending {
    inner: Mutex<BTreeMap<String, Slot>>,
}

enum Slot {
    Approval(oneshot::Sender<ApprovalDecision>),
    Question(oneshot::Sender<Answered>),
}

impl Pending {
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers `request_id` as an approval to be answered, and returns
    /// what waits for the answer. `None` when the id is already pending,
    /// which would make one answer settle two requests.
    pub fn approval(&self, request_id: &str) -> Option<oneshot::Receiver<ApprovalDecision>> {
        let (sender, receiver) = oneshot::channel();
        let mut pending = self.inner.lock();
        if pending.contains_key(request_id) {
            return None;
        }
        pending.insert(request_id.to_string(), Slot::Approval(sender));
        Some(receiver)
    }

    /// Registers `request_id` as a question to be answered.
    pub fn question(&self, request_id: &str) -> Option<oneshot::Receiver<Answered>> {
        let (sender, receiver) = oneshot::channel();
        let mut pending = self.inner.lock();
        if pending.contains_key(request_id) {
            return None;
        }
        pending.insert(request_id.to_string(), Slot::Question(sender));
        Some(receiver)
    }

    /// Settles an approval with `decision`; `false` when nothing of that id
    /// waits, so a late or repeated answer changes nothing.
    pub fn answer_approval(&self, request_id: &str, decision: ApprovalDecision) -> bool {
        match self.inner.lock().remove(request_id) {
            Some(Slot::Approval(sender)) => sender.send(decision).is_ok(),
            Some(slot) => {
                self.inner.lock().insert(request_id.to_string(), slot);
                false
            }
            None => false,
        }
    }

    /// Settles a question with `answer`.
    pub fn answer_question(&self, answer: &QuestionAnswer) -> bool {
        let settled = Answered::from_answer(answer);
        match self.inner.lock().remove(&answer.request_id) {
            Some(Slot::Question(sender)) => sender.send(settled).is_ok(),
            Some(slot) => {
                self.inner.lock().insert(answer.request_id.clone(), slot);
                false
            }
            None => false,
        }
    }

    /// Drops every waiting request, which is what a turn that ended without
    /// an answer, or a connection that closed, leaves behind.
    pub fn clear(&self) {
        self.inner.lock().clear();
    }
}

impl Answered {
    fn from_answer(answer: &QuestionAnswer) -> Self {
        if answer.cancelled {
            return Self::Cancelled;
        }
        Self::Answers(answer.answers.clone().unwrap_or(serde_json::Value::Null))
    }
}
