// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! What a call into the Agent answers when it comes back: `AgentReply` as
//! a task's outcome, and the peer the interface reached.

use super::*;

/// The outcome of a call into the Agent that ran as a task.
pub(crate) enum AgentReply {
    Input(inputs::InputReply),
    /// `/remote` reached a peer: from now on the interface drives it.
    /// The interface now drives `backend`. `reached` is the peer it reaches,
    /// when it is one: a peer keeps its sessions — and their turns — running
    /// while no connection carries them, so reaching the peer the session
    /// shown belongs to rejoins it rather than starting over.
    RemoteConnected {
        backend: Arc<dyn backend::AgentBackend>,
        reached: Option<String>,
    },
    /// An approval the peer asked for, to be shown in the same overlay a
    /// local turn's uses. It is the peer's command, so the overlay says so;
    /// the choice goes back through `Op::PeerApproval`.
    PeerApproval {
        session_id: AgentSessionId,
        request: Box<ApprovalRequest>,
    },
    /// A question the peer asked, to be shown in the overlay a local turn's
    /// uses.
    PeerQuestion {
        session_id: AgentSessionId,
        request: Box<AgentUserInputRequest>,
    },
    /// The peer's connection is gone. The turn it was waiting on is still
    /// running there: the interface stops waiting for it — the reason the
    /// notice beside this one gives — and `/remote` takes the session back
    /// over.
    ConnectionLost,
    /// Whether this connection may write to the session: shared control, or
    /// exclusive control held by it or by another connection.
    SessionControl {
        session_id: AgentSessionId,
        can_write: bool,
    },
    ReloadSession(AgentSessionId),
    Admission {
        operation: uuid::Uuid,
        result: Result<AgentTurnAccepted, (String, UserMessage)>,
    },
    Failed(String),
    /// The session the interface now shows: one reopened, or none yet.
    SessionOpened(Box<OpenedSession>),
    SessionLeft(AgentSessionId, Box<(OpenedSession, SessionReply)>),
    /// The session the first message (or a command) asked for exists.
    SessionCreated(AgentSessionId, Result<(), String>),
    SessionNotCreated(String),
    /// What a command found, for the chat to show as it is.
    Update(Box<TurnUpdate>),
    Status(status::Read),
    /// The review that ran ended.
    ReviewEnded(ReviewEnd),
    /// The working directory moved into a new worktree (`/worktree`).
    EnteredWorktree(workspace::EnteredWorktree),
    /// What a finished call of `session_id` shows.
    ToolDisplayed {
        session_id: AgentSessionId,
        call_id: String,
        display: Option<AgentToolCallDisplay>,
    },
    /// A subagent's approval or question, its title read off the interface's
    /// thread: shown in the same overlay a session's own uses.
    ChildRequest {
        child: AgentSessionId,
        turn_id: AgentTurnId,
        generation: AgentGeneration,
        request: children::ChildRequest,
    },
    /// The session's woken turn was submitted: started with the events it
    /// delivers, or not (nothing was left to deliver), or refused.
    WakeTurn(Result<Option<AgentWakeTurnAccepted>, String>),
}

/// A peer this interface reached, and the backend that reaches it.
pub(crate) struct ReachedPeer {
    pub(crate) url: Option<String>,
    pub(crate) session: Option<AgentSessionId>,
    pub(crate) roots: Vec<PathBuf>,
    pub(crate) backend: Arc<dyn backend::AgentBackend>,
}
