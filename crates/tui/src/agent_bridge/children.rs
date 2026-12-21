//! What a subagent of the shown session asks of a person. The Agent tells
//! the host each approval and question a subagent's turn asks, and when it
//! is answered or the turn ends (`AgentBackgroundEvent::Child`): the bridge
//! shows it as the session's own, labelled with the subagent's title
//! (`Subagent counter: ...`), answers it on the subagent, and closes it when
//! it is answered elsewhere or the subagent's turn ends. Those still asked
//! when the session's own turn ends are shown again, since its end closes
//! what is shown.
//!
//! The Agent tells each once, as it happens: a session opened while a
//! subagent waits (resumed, or come back to from a subagent shown in its
//! place) reads its running subagents' journals once for what they still
//! ask.

use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

use hanafubuki_agent_approval::{ApprovalRequest, ApprovalRequestId, ApprovalUserDecision};
use hanafubuki_agent_client_types::{AgentBackgroundEvent, AgentSubagentState};
use hanafubuki_agent_session_types::{
    AgentEvent, AgentEventKind, AgentGeneration, AgentSessionId, AgentTurnId, AgentUserInputAnswer,
    AgentUserInputRequest, AgentUserInputRequestId,
};

use super::{AgentBridge, AgentReply, TurnUpdate};
use crate::app_event::{AppEvent, AppEventSender};

/// What a subagent asked of a person, on its way from the event to the
/// overlay: the bridge reads its title and whether it still waits off the
/// interface's thread, then this reply shows it.
#[derive(Debug)]
pub(crate) enum ChildRequest {
    Approval(Box<ApprovalRequest>),
    Question(Box<AgentUserInputRequest>),
}

/// What the subagents ask that the bridge shows, by request.
#[derive(Default)]
pub(super) struct ChildRequests {
    approvals: HashMap<ApprovalRequestId, Asked<ApprovalRequest>>,
    questions: HashMap<AgentUserInputRequestId, Asked<AgentUserInputRequest>>,
}

/// A request as shown, labelled, and the turn that answers it.
struct Asked<T> {
    child: AgentSessionId,
    turn_id: AgentTurnId,
    generation: AgentGeneration,
    shown: T,
}

impl AgentBridge {
    /// An event of a subagent's turn in `root`'s tree: what it asks is
    /// shown when `root` is the session shown.
    pub(super) fn child_event(
        &mut self,
        root: AgentSessionId,
        event: AgentEvent,
    ) -> Option<TurnUpdate> {
        if Some(root) != self.session_id {
            return None;
        }
        let AgentEvent {
            session_id: child,
            turn_id,
            generation,
            sequence,
            activity,
            kind,
        } = event;
        let turn_id = turn_id?;
        let asked_event = |kind| AgentEvent {
            session_id: child,
            turn_id: Some(turn_id),
            generation,
            sequence,
            activity: activity.clone(),
            kind,
        };
        match kind {
            AgentEventKind::ApprovalRequested { request }
                if !self.children.approvals.contains_key(&request.request_id) =>
            {
                let check = asked_event(AgentEventKind::ApprovalRequested {
                    request: request.clone(),
                });
                self.show_child_request(check, ChildRequest::Approval(Box::new(request)));
                None
            }
            AgentEventKind::UserInputRequested { request }
                if !self.children.questions.contains_key(&request.request_id) =>
            {
                let check = asked_event(AgentEventKind::UserInputRequested {
                    request: request.clone(),
                });
                self.show_child_request(check, ChildRequest::Question(Box::new(request)));
                None
            }
            AgentEventKind::ApprovalResolved { request_id, .. } => self
                .children
                .approvals
                .remove(&request_id)
                .map(|_| TurnUpdate::ApprovalResolved(request_id)),
            AgentEventKind::UserInputResolved { resolution } => self
                .children
                .questions
                .remove(&resolution.request_id)
                .map(|_| TurnUpdate::UserInputResolved(resolution.request_id)),
            kind if kind.is_terminal() => {
                self.close_child_requests(child);
                None
            }
            _ => None,
        }
    }

    /// Reads the subagent's title and whether its request still waits off the
    /// interface's thread, as a [`AgentReply::ChildRequest`] then shows it.
    fn show_child_request(&self, event: AgentEvent, request: ChildRequest) {
        let backend = self.backend.clone();
        let app_event_tx = self.app_event_tx.clone();
        let child = event.session_id;
        let (Some(turn_id), generation) = (event.turn_id, event.generation) else {
            return;
        };
        self.io.handle().spawn(async move {
            // Opening a session reads its pending requests off-thread. A live
            // resolution can reach the interface before that initial read.
            if request_resolved(&*backend, &event).await {
                return;
            }
            let title = child_title(&*backend, child).await;
            let request = match request {
                ChildRequest::Approval(mut request) => {
                    request.action.summary =
                        format!("Subagent {title}: {}", request.action.summary);
                    ChildRequest::Approval(request)
                }
                ChildRequest::Question(mut request) => {
                    for question in &mut request.questions {
                        question.header = format!("Subagent {title}: {}", question.header);
                    }
                    ChildRequest::Question(request)
                }
            };
            app_event_tx.send(AppEvent::AgentReply(AgentReply::ChildRequest {
                child,
                turn_id,
                generation,
                request,
            }));
        });
    }

    /// The subagent's request `request` arrived, its title read: shown when
    /// the same request is not already in the list.
    pub(super) fn child_request(
        &mut self,
        child: AgentSessionId,
        turn_id: AgentTurnId,
        generation: AgentGeneration,
        request: ChildRequest,
    ) -> Option<TurnUpdate> {
        match request {
            ChildRequest::Approval(request) => {
                if self.children.approvals.contains_key(&request.request_id) {
                    return None;
                }
                let shown = (*request).clone();
                let asked = Asked {
                    child,
                    turn_id,
                    generation,
                    shown,
                };
                self.children.approvals.insert(request.request_id, asked);
                Some(TurnUpdate::ApprovalRequested(*request))
            }
            ChildRequest::Question(request) => {
                if self.children.questions.contains_key(&request.request_id) {
                    return None;
                }
                let shown = (*request).clone();
                let asked = Asked {
                    child,
                    turn_id,
                    generation,
                    shown,
                };
                self.children.questions.insert(request.request_id, asked);
                Some(TurnUpdate::UserInputRequested(*request))
            }
        }
    }

    /// Answers a subagent's approval shown in the parent; `None` when
    /// `request_id` is the session's own.
    pub(super) fn resolve_child_approval(
        &mut self,
        request_id: ApprovalRequestId,
        decision: ApprovalUserDecision,
    ) -> Option<Option<TurnUpdate>> {
        let asked = self.children.approvals.remove(&request_id)?;
        // A subagent is a session of the driven Agent, so its answer goes to
        // that Agent like the session's own does.
        let backend = self.backend.clone();
        self.spawn_with(move |runtime| async move {
            let _ = runtime;
            backend
                .resolve_approval(
                    asked.child,
                    asked.turn_id,
                    asked.generation,
                    request_id,
                    decision,
                )
                .await
                .map_err(|error| format!("the subagent's approval was not answered: {error}"))
        });
        Some(None)
    }

    /// Answers a subagent's question shown in the parent; the answers back
    /// when `request_id` is the session's own.
    pub(super) fn resolve_child_question(
        &mut self,
        request_id: AgentUserInputRequestId,
        answers: Vec<AgentUserInputAnswer>,
    ) -> Result<Option<TurnUpdate>, Vec<AgentUserInputAnswer>> {
        let Some(asked) = self.children.questions.remove(&request_id) else {
            return Err(answers);
        };
        let backend = self.backend.clone();
        self.spawn_with(move |runtime| async move {
            let _ = runtime;
            backend
                .resolve_user_input(
                    asked.child,
                    asked.turn_id,
                    asked.generation,
                    request_id,
                    answers,
                )
                .await
                .map_err(|error| format!("the subagent's question was not answered: {error}"))
        });
        Ok(None)
    }

    /// The session's turn ended, which closes what is shown: what the
    /// subagents still ask is shown again.
    pub(super) fn reshow_child_requests(&self) {
        let approvals = (self.children.approvals.values())
            .map(|asked| TurnUpdate::ApprovalRequested(asked.shown.clone()));
        let questions = (self.children.questions.values())
            .map(|asked| TurnUpdate::UserInputRequested(asked.shown.clone()));
        for update in approvals.chain(questions) {
            self.send_update(update);
        }
    }

    /// Another session is shown: what its subagents still ask is read once.
    pub(super) fn read_child_requests(&mut self) {
        self.children = ChildRequests::default();
        if self.backend.is_remote() {
            return;
        }
        let Some(parent) = self.session_id else {
            return;
        };
        let backend = self.backend.clone();
        let app_event_tx = self.app_event_tx.clone();
        self.io.handle().spawn(async move {
            read_asked(&*backend, parent, &app_event_tx).await;
        });
    }

    /// `child`'s turn ended: what it asked is moot.
    fn close_child_requests(&mut self, child: AgentSessionId) {
        let approvals = self.children.approvals.iter();
        let closed_approvals = (approvals.filter(|(_, asked)| asked.child == child))
            .map(|(request_id, _)| *request_id)
            .collect::<Vec<_>>();
        let questions = self.children.questions.iter();
        let closed_questions = (questions.filter(|(_, asked)| asked.child == child))
            .map(|(request_id, _)| *request_id)
            .collect::<Vec<_>>();
        for request_id in closed_approvals {
            self.children.approvals.remove(&request_id);
            self.send_update(TurnUpdate::ApprovalResolved(request_id));
        }
        for request_id in closed_questions {
            self.children.questions.remove(&request_id);
            self.send_update(TurnUpdate::UserInputResolved(request_id));
        }
    }

    fn send_update(&self, update: TurnUpdate) {
        let update = AgentReply::Update(Box::new(update));
        self.app_event_tx.send(AppEvent::AgentReply(update));
    }
}

/// The subagent's title, as its requests name it; its id when it has none.
async fn child_title(backend: &dyn super::backend::AgentBackend, child: AgentSessionId) -> String {
    backend
        .read_snapshot(child)
        .await
        .ok()
        .and_then(|snapshot| snapshot.title)
        .map_or_else(|| child.to_string(), |title| title.value)
}

/// Whether `request` was answered or its turn ended after it was asked.
async fn request_resolved(
    backend: &dyn super::backend::AgentBackend,
    request: &AgentEvent,
) -> bool {
    let (id, seq) = (request.session_id, request.sequence);
    let Ok(later) = backend.events_since(id, Some(seq)).await else {
        return true;
    };
    later.events.iter().any(|event| {
        if event.turn_id == request.turn_id && event.kind.is_terminal() {
            return true;
        }
        match (&request.kind, &event.kind) {
            (
                AgentEventKind::ApprovalRequested { request },
                AgentEventKind::ApprovalResolved { request_id, .. },
            ) => request.request_id == *request_id,
            (
                AgentEventKind::UserInputRequested { request },
                AgentEventKind::UserInputResolved { resolution },
            ) => request.request_id == resolution.request_id,
            _ => false,
        }
    })
}

/// Tells the loop what `parent`'s running subagents still ask, as the Agent
/// would have, from their journals: an approval or a question asked and not
/// answered, in a turn that has not ended, and an approval not expired.
async fn read_asked(
    backend: &dyn super::backend::AgentBackend,
    parent: AgentSessionId,
    app_event_tx: &AppEventSender,
) {
    let Ok(statuses) = backend.background_tasks(parent).await else {
        return;
    };
    let running = statuses
        .agents
        .iter()
        .filter(|status| status.status == AgentSubagentState::Running);
    for status in running {
        let Ok(batch) = backend.events_since(status.session_id, None).await else {
            continue;
        };
        for event in asked(batch.events) {
            let child = AgentBackgroundEvent::Child {
                root: parent,
                session_id: status.session_id,
                event: Box::new(event),
            };
            app_event_tx.send(AppEvent::AgentBackground(child));
        }
    }
}

/// The requests of `events` (a journal) still waiting for an answer.
fn asked(events: Vec<AgentEvent>) -> Vec<AgentEvent> {
    let mut asked: Vec<AgentEvent> = Vec::new();
    for event in events {
        match &event.kind {
            AgentEventKind::ApprovalRequested { request } if request.expires_at_ms > now() => {
                asked.push(event)
            }
            AgentEventKind::UserInputRequested { .. } => asked.push(event),
            AgentEventKind::ApprovalResolved { request_id, .. } => asked.retain(|asked| {
                !matches!(&asked.kind, AgentEventKind::ApprovalRequested { request }
                    if request.request_id == *request_id)
            }),
            AgentEventKind::UserInputResolved { resolution } => asked.retain(|asked| {
                !matches!(&asked.kind, AgentEventKind::UserInputRequested { request }
                    if request.request_id == resolution.request_id)
            }),
            kind if kind.is_terminal() => asked.clear(),
            _ => {}
        }
    }
    asked
}

fn now() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis())
}
