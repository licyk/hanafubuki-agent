//! A session's committed history as the chat shows it: the transcript a
//! reopened session replays, and what a call that just finished shows (tool
//! events carry neither its output nor its arguments). A call is shown as
//! its tool's presenter says (`AgentToolCallDisplay`).

use hanafubuki_agent_session_types::{
    AgentRevision, AgentSessionId, AgentSessionMode, AgentToolCallDisplay, AgentTurnId,
};

use super::{AgentBridge, AgentReply, TurnUpdate};
use crate::app_event::{AppEvent, AppEventSender};

/// What the interface shows from now on: a reopened session, or no
/// session yet (at the start, after `/new`), which the next message creates.
#[derive(Debug)]
pub(crate) struct OpenedSession {
    pub(crate) replay: Replay,
    pub(crate) commands: super::resume::RunningCommands,
    pub(crate) status: Option<Box<super::SessionStatus>>,
    pub(crate) directory: Option<String>,
    pub(crate) consumed: Option<(hanafubuki_agent_session_types::AgentTurnAccepted, u64)>,
    pub(crate) running: Option<hanafubuki_agent_session_types::AgentTurnAccepted>,
    pub(crate) target: super::InputTarget,
    pub(crate) work: Option<super::WorkSnapshot>,
    /// The session's model; with none yet, the one it will get.
    pub(crate) model: String,
    pub(crate) mode: AgentSessionMode,
    /// Its latest transcript items, oldest first; empty for a new session.
    pub(crate) transcript: Vec<ReplayedItem>,
    /// Where the items left out begin, when older items were left out.
    pub(crate) older: Option<OlderTranscript>,
    /// With no session: what must be set up before the first message can
    /// run (`setup_needed`).
    pub(crate) setup_needed: super::SetupNeeded,
}

/// The page of a session's transcript before the ones read so far.
#[derive(Clone, Debug)]
pub(crate) struct OlderTranscript {
    pub(crate) session_id: AgentSessionId,
    pub(crate) cursor: String,
    pub(crate) side: bool,
    /// The revision the first page was read at, so later pages read the
    /// same history.
    pub(crate) through_revision: AgentRevision,
}

pub(crate) use hanafubuki_agent_client_types::AgentTranscriptEntry as ReplayedItem;

/// Older peers expose full timing for their latest turn only through its snapshot.
pub(super) fn restore_latest_completion(
    entries: &mut Vec<ReplayedItem>,
    snapshot: &hanafubuki_agent_session_types::AgentSessionRuntimeSnapshot,
) {
    use hanafubuki_agent_session_types::{AgentTurnPhase, AgentTurnTiming};
    let Some(turn) = snapshot
        .turn
        .as_ref()
        .filter(|turn| turn.phase == AgentTurnPhase::Completed)
    else {
        return;
    };
    let Some(id) = turn.final_answer_message_id else {
        return;
    };
    let key = (snapshot.id.value(), turn.id.value());
    let mut contains_answer = false;
    for entry in entries.iter() {
        match entry {
            ReplayedItem::TurnTiming {
                source,
                turn,
                timing,
            } if (*source, *turn) == key && timing.turn_completed_at_millis.is_some() => return,
            ReplayedItem::Assistant {
                turn: Some(owner),
                message_id: Some(message),
                ..
            } if *owner == key && *message == id => contains_answer = true,
            _ => {}
        }
    }
    if contains_answer {
        entries.push(ReplayedItem::FinalAnswer {
            source: key.0,
            turn: key.1,
            message_id: Some(id),
        });
        entries.push(ReplayedItem::TurnTiming {
            source: key.0,
            turn: key.1,
            timing: AgentTurnTiming::completed(
                turn.created_at,
                turn.updated_at,
                turn.reasoning.turn_completed_millis,
            ),
        });
    }
}

impl AgentBridge {
    pub(super) fn install_session(&mut self, mut opened: OpenedSession) -> TurnUpdate {
        self.replay = std::mem::take(&mut opened.replay);
        self.session_id = opened.target.session_id();
        self.admitting = None;
        self.turn = opened.running;
        self.followed_inputs.clear();
        self.last_followed_start = opened.running.map(|turn| turn.turn_id);
        self.turn_running = self.turn.is_some();
        self.setup_failed = false;
        if let Some(id) = self.session_id {
            self.pending_worktree = None;
            self.read_inputs(id);
        } else {
            opened.target = self.input_target();
        }
        self.load_session_status(opened.status.clone());
        // Its subagents may still work, and ask.
        if !self.watch_only {
            self.read_child_requests();
        }
        TurnUpdate::SessionOpened(opened)
    }

    /// Read the original command for an abbreviated start, or the finished display.
    /// Project the matching history items just as replay does, including on a peer.
    pub(super) fn read_tool_display(
        &self,
        session_id: AgentSessionId,
        turn_id: Option<AgentTurnId>,
        call_id: String,
        command_only: bool,
    ) {
        let backend = self.backend.clone();
        let mut reply = DisplayReply {
            app_event_tx: self.app_event_tx.clone(),
            session_id,
            call_id,
            display: None,
            command_only,
        };
        self.io.handle().spawn(async move {
            let shown = backend
                .tool_display(session_id, turn_id, reply.call_id.clone())
                .await
                .ok()
                .flatten();
            reply.shows(shown);
        });
    }
}

/// Sent when dropped: after the read, or in place of one.
struct DisplayReply {
    app_event_tx: AppEventSender,
    session_id: AgentSessionId,
    call_id: String,
    display: Option<AgentToolCallDisplay>,
    command_only: bool,
}

impl DisplayReply {
    fn shows(&mut self, display: Option<AgentToolCallDisplay>) {
        self.display = display;
    }
}

impl Drop for DisplayReply {
    fn drop(&mut self) {
        if self.command_only {
            if let Some(script) = self.display.take().and_then(|shown| shown.subject) {
                self.app_event_tx
                    .send(AppEvent::AgentReply(AgentReply::Update(Box::new(
                        TurnUpdate::CommandScript(
                            self.session_id,
                            std::mem::take(&mut self.call_id),
                            script,
                        ),
                    ))));
            }
            return;
        }
        self.app_event_tx
            .send(AppEvent::AgentReply(AgentReply::ToolDisplayed {
                session_id: self.session_id,
                call_id: std::mem::take(&mut self.call_id),
                display: self.display.take(),
            }));
    }
}

/// Notifications before the snapshot were already represented by it.
/// When a commit overtook the first page, the refreshed snapshot may
/// also cover new, still uncommitted output from the active turn.
#[derive(Default, Debug)]
pub(crate) struct Replay {
    first: u64,
    next: u64,
    active: Option<Box<ActiveReplay>>,
}

#[derive(Debug, Default)]
struct ActiveReplay {
    turn: (u64, u64),
    messages: std::collections::BTreeSet<hanafubuki_agent_session_types::AgentMessageId>,
    calls: std::collections::BTreeSet<String>,
    live: std::collections::BTreeSet<String>,
}

impl Replay {
    pub(super) fn at(
        first: u64,
        next: u64,
        items: &[ReplayedItem],
        running: Option<(u64, u64)>,
    ) -> Self {
        let active = running.filter(|_| next > first).map(|turn| {
            let mut active = Box::new(ActiveReplay {
                turn,
                ..Default::default()
            });
            for item in items {
                match item {
                    ReplayedItem::Assistant {
                        turn: Some(owner),
                        message_id: Some(id),
                        ..
                    }
                    | ReplayedItem::Plan {
                        turn: Some(owner),
                        message_id: Some(id),
                        ..
                    } if *owner == turn => {
                        active.messages.insert(*id);
                    }
                    ReplayedItem::UserShellCommand {
                        turn: Some(owner),
                        call_id,
                        ..
                    }
                    | ReplayedItem::Tool {
                        turn: Some(owner),
                        call_id,
                        ..
                    } if *owner == turn => {
                        active.calls.insert(call_id.clone());
                    }
                    _ => {}
                }
            }
            active
        });
        Self {
            first,
            next,
            active,
        }
    }

    pub(super) fn with_running(mut self, commands: &super::resume::RunningCommands) -> Self {
        if let Some(overlap) = self.active.as_mut() {
            for command in &commands.calls {
                overlap.calls.remove(&command.id);
                overlap.live.insert(command.id.clone());
            }
        }
        self
    }

    pub(super) fn accepts(&mut self, event: &hanafubuki_agent_session_types::AgentEvent) -> bool {
        use hanafubuki_agent_session_types::AgentEventKind::*;
        let sequence = event.sequence.value();
        if sequence >= self.next {
            self.active = None;
            return true;
        }
        if sequence < self.first {
            return false;
        }
        // These resolve requests delivered on the dedicated interaction channel.
        if matches!(
            event.kind,
            ApprovalResolved { .. } | UserInputResolved { .. }
        ) {
            return true;
        }
        let Some(active) = self.active.as_ref() else {
            return false;
        };
        if event
            .turn_id
            .map(|id| (event.session_id.value(), id.value()))
            != Some(active.turn)
        {
            return false;
        }
        match &event.kind {
            AssistantMessageStarted { message_id, .. }
            | AssistantTextDelta { message_id, .. }
            | AssistantMessageCompleted { message_id, .. }
            | ProposedPlanStarted { message_id, .. }
            | ProposedPlanDelta { message_id, .. }
            | ProposedPlanCompleted { message_id, .. } => !active.messages.contains(message_id),
            ToolInputPreview { call_id, .. } | ToolStarted { call_id, .. } => {
                !active.calls.contains(call_id) && !active.live.contains(call_id)
            }
            ToolExecutionFinished { call_id, .. } | ToolCompleted { call_id, .. } => {
                !active.calls.contains(call_id)
            }
            ExecutionProgress { .. } | AsyncQuestionsAsked { .. } | SteeringConsumed { .. } => true,
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests;
