//! `/review` onto the facade's review calls: whether the session can be
//! reviewed and what it can review against, the review itself (it waits
//! for the whole review, so it runs as a task of the Agent's runtime), and
//! its cancellation. While a review runs no turn does: Esc cancels it, and
//! the chat holds a message sent meanwhile until it ends, so the next turn
//! reads what the review found.

use hanafubuki_agent_client_types::{AgentReviewOutput, AgentReviewTarget, AgentReviewTargets};
use hanafubuki_agent_session_types::AgentSessionId;

use super::{AgentBridge, AgentReply, TurnUpdate};

/// Why a session cannot be reviewed yet: the review's findings are told to
/// the conversation, whose history starts with a turn.
const NO_TURN_YET: &str = "Send a message first; a review reports back into a conversation.";

/// What `/review` asks of the Agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ReviewCall {
    /// The picker: whether the session can be reviewed, and the branches
    /// and commits to choose from.
    Open,
    Start(AgentReviewTarget),
    Cancel,
}

/// What the Agent answered `/review`.
#[derive(Debug)]
pub(crate) enum ReviewReply {
    /// The session can be reviewed; the targets, or why they were not read
    /// (outside a repository, say).
    Ready(Result<AgentReviewTargets, String>),
    /// The review runs; what it looks at, in a few words.
    Started(String),
    Cancelling,
    Ended(ReviewEnd),
    /// A call failed; a review that runs goes on.
    Failed(String),
}

#[derive(Debug)]
pub(crate) enum ReviewEnd {
    Finished(Box<AgentReviewOutput>),
    Cancelled,
    Failed(String),
}

/// The review that runs: the session it reports to.
pub(super) struct RunningReview {
    parent: AgentSessionId,
}

impl AgentBridge {
    pub(super) fn review_call(&mut self, call: ReviewCall) -> Option<TurnUpdate> {
        let reply = match call {
            ReviewCall::Open => match self.reviewable() {
                Ok(session) => {
                    let backend = self.backend.clone();
                    self.spawn(async move {
                        let targets = backend.review_targets(session).await;
                        Ok(Some(reply(ReviewReply::Ready(targets))))
                    });
                    return None;
                }
                Err(error) => ReviewReply::Failed(error),
            },
            ReviewCall::Start(target) => self
                .start_review(target)
                .unwrap_or_else(ReviewReply::Failed),
            ReviewCall::Cancel => match self.cancel_review() {
                Ok(Some(reply)) => reply,
                Ok(None) => return None,
                Err(error) => ReviewReply::Failed(error),
            },
        };
        Some(TurnUpdate::Review(reply))
    }

    pub(super) fn review_ended(&mut self, end: ReviewEnd) -> Option<TurnUpdate> {
        self.review = None;
        self.retry_missed_wake();
        Some(TurnUpdate::Review(ReviewReply::Ended(end)))
    }

    pub(super) fn review_running(&self) -> bool {
        self.review.is_some()
    }

    /// The session, when a review of it can start: it exists, has had a
    /// turn, and neither a turn nor a review runs.
    fn reviewable(&self) -> Result<AgentSessionId, String> {
        if self.review.is_some() {
            return Err("A review is running; Esc or /review cancel stops it.".to_string());
        }
        if self.turn_running {
            return Err("a review does not start while a turn runs.".to_string());
        }
        let session_id = self.session_id.ok_or(NO_TURN_YET)?;
        Ok(session_id)
    }

    fn start_review(&mut self, target: AgentReviewTarget) -> Result<ReviewReply, String> {
        let parent = self.reviewable()?;
        let hint = target_hint(&target);
        self.review = Some(RunningReview { parent });
        // The review runs where the session does, so a peer reviews its own
        // repository. What it did is the backend's word: a review it could not
        // run there says so in the reviewer's language, and an interrupt is
        // still an interrupt.
        let backend = self.backend.clone();
        self.spawn(async move {
            let end = match backend.start_review(parent, target).await {
                Ok(super::backend::ReviewRun::Finished(output)) => ReviewEnd::Finished(output),
                Ok(super::backend::ReviewRun::Cancelled) => ReviewEnd::Cancelled,
                Ok(super::backend::ReviewRun::Unavailable(reason)) => {
                    ReviewEnd::Failed(unavailable(reason))
                }
                Err(error) => ReviewEnd::Failed(format!("the review failed: {error}")),
            };
            Ok(Some(AgentReply::ReviewEnded(end)))
        });
        Ok(ReviewReply::Started(hint))
    }

    /// Interrupts the review session that runs: a child of the session of
    /// origin `Review` whose turn has not ended (the earlier reviews are
    /// children too).
    fn cancel_review(&mut self) -> Result<Option<ReviewReply>, String> {
        let parent = self.session_id.ok_or("No review is running.")?;
        let waiting = self
            .review
            .as_ref()
            .is_some_and(|review| review.parent == parent);
        let backend = self.backend.clone();
        self.spawn(async move {
            let result = match backend.cancel_review(parent).await {
                Ok(()) if waiting => return Ok(None),
                Ok(()) => AgentReply::ReviewEnded(ReviewEnd::Cancelled),
                Err(error) => reply(ReviewReply::Failed(error)),
            };
            Ok(Some(result))
        });
        Ok(waiting.then_some(ReviewReply::Cancelling))
    }
}

fn reply(reply: ReviewReply) -> AgentReply {
    AgentReply::Update(Box::new(TurnUpdate::Review(reply)))
}

fn unavailable(reason: String) -> String {
    format!("reviews are unavailable: {reason}")
}

/// What a review looks at, as the status line and the transcript say it
/// (the review plugin's words).
fn target_hint(target: &AgentReviewTarget) -> String {
    match target {
        AgentReviewTarget::UncommittedChanges => "current changes".to_string(),
        AgentReviewTarget::BaseBranch { branch } => format!("changes against '{branch}'"),
        AgentReviewTarget::Commit { sha, title } => {
            let short_sha: String = sha.chars().take(7).collect();
            match title {
                Some(title) => format!("commit {short_sha}: {title}"),
                None => format!("commit {short_sha}"),
            }
        }
        AgentReviewTarget::Custom { instructions } => instructions.trim().to_string(),
    }
}
