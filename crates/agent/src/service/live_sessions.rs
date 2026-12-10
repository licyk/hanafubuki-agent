use crate::{AgentActivityPhase, AgentApplicationService, AgentSessionRuntimeSnapshot};
pub use hanafubuki_agent_client_types::{AgentLiveSession, AgentWaiting};

impl AgentApplicationService {
    pub fn live_session_summaries(&self) -> Vec<AgentLiveSession> {
        let mut live: Vec<AgentLiveSession> = self
            .session_snapshots()
            .into_iter()
            .filter(|snapshot| !snapshot.ephemeral)
            .map(live_session)
            .collect();
        live.sort_by_key(|session| session.session_id);
        live
    }
}

fn live_session(snapshot: AgentSessionRuntimeSnapshot) -> AgentLiveSession {
    let running = snapshot
        .turn
        .as_ref()
        .is_some_and(|turn| !turn.phase.is_terminal());
    let mut activities = snapshot
        .active_activities
        .iter()
        .filter(|_| running)
        .filter(|activity| !activity.phase.is_terminal());
    let approval = activities
        .clone()
        .find(|activity| activity.phase == AgentActivityPhase::WaitingForApproval)
        .map(|activity| {
            let presentation = &activity.presentation;
            presentation
                .subject
                .clone()
                .unwrap_or_else(|| label(presentation.action.as_str()))
        });
    let question = snapshot
        .pending_user_input
        .as_ref()
        .and_then(|request| request.questions.first())
        .map(|question| question.question.clone());
    let waiting = approval
        .map(AgentWaiting::Approval)
        .or(question.map(AgentWaiting::Question));
    let activity = activities.next_back().map(|activity| {
        let presentation = &activity.presentation;
        let action = label(presentation.action.as_str());
        match &presentation.subject {
            Some(subject) => format!("{action}: {subject}"),
            None => action,
        }
    });
    AgentLiveSession {
        session_id: snapshot.id,
        parent: snapshot.parent_session_id,
        revision: snapshot.revision,
        waiting,
        activity,
        pending_wake_events: snapshot.pending_wake_events,
    }
}

/// An action's name as words: `run_command` is `Run command`.
fn label(action: &str) -> String {
    let words = action.replace('_', " ");
    let mut characters = words.chars();
    characters
        .next()
        .map(|first| first.to_uppercase().chain(characters).collect())
        .unwrap_or_default()
}
