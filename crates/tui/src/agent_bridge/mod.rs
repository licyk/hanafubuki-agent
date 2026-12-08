//! The one adapter between the interface and the Agent (it stands where
//! Codex's TUI has its `ConversationManager` and `CodexConversation`): it
//! maps the Agent's turn events onto what the chat widget shows
//! ([`TurnUpdate`]), and the interface's [`Op`]s onto calls of the facade:
//! the turn's (here), the slash commands' (`commands`, `sessions`,
//! `permissions`, `workspace`; `/review`, `/goal`, `/hooks` and
//! `/subagents` in modules of their own, the side conversation in `side`),
//! the steering of a running turn (`steering`), the reading of a session's
//! transcript into what the chat replays and of a finished call's display
//! (`replay`), and the editing of an earlier message (`edit`); the Agent's
//! events become updates in `events`. What the person sends while the Agent
//! works is queued by the chat; the bridge only starts and steers turns.
//!
//! The interface starts with no session: the first message creates it, or
//! a command that needs one (`Op::EnsureSession`), and `/new` drops back to
//! none. What is asked while it is being created waits for it.
//!
//! It runs on the app loop's thread. The Agent's sink only forwards events
//! into the loop's channel (`emit` must not block); a call that waits runs
//! as a task of the Agent's runtime and reports back with an
//! [`AgentReply`].

mod agents;
mod approvals;
pub mod backend;
mod background;
mod catalog;
mod center_reads;
mod children;
mod commands;
mod edit;
mod effort;
mod events;
mod work;
pub(crate) use work::WorkSnapshot;
mod goal;
mod hooks;
mod mcp;
mod mentions;
pub(crate) mod model_list;
mod permissions;
mod plugins;
mod providers;
mod recent_messages;
mod recovery;
mod remote_session;
mod replay;
mod review;
mod sessions;
mod settings;
mod side;
mod side_prompts;
mod sidebar_files;
mod start;
mod status;
mod steering;
mod subagents;
mod tasks;
mod workspace;

use std::path::PathBuf;
use std::sync::Arc;

use hanafubuki_agent::{
    AgentAvailability, AgentEventSink, AgentGoal, AgentHandle, AgentPermissionMode,
    AgentReasoningId, AgentReasoningSnapshot, AgentRuntime, AgentSessionContext, AgentSessionId,
    AgentSessionMode, AgentSlot, AgentToolCallDisplay, AgentTurnAccepted, AgentUserInputRequest,
    AgentUserInputRequestId, AgentWakeTurnAccepted, ApprovalRequest, ApprovalRequestId,
    ModelReasoningEffort, SkillCatalogSnapshot,
};
use tokio::sync::oneshot;

use crate::app_event::{AppEvent, AppEventSender, Op};
pub(crate) use background::BackgroundSink;
pub(crate) use catalog::{CatalogCall, CatalogOutcome, CatalogReply};
pub(crate) use center_reads::{
    CenterJob, CenterRead, CenterReader, Exchange, LiveSession, RootsRead, Waiting,
};
pub(crate) use commands::{with_model, RoleChoices, StatusReport};
pub(crate) use effort::{EffortCall, EffortChoices};
pub(crate) use events::StatusSink;
use events::{DiscardSink, EventSink};
pub(crate) use goal::{GoalCall, GoalReply};
pub(crate) use hooks::{needing_review, HooksCall, HooksReply};
pub(crate) use mcp::{McpCall, McpReply};
pub(crate) use permissions::DeniedAction;
pub(crate) use plugins::{PluginsCall, PluginsDone, PluginsReply, PluginsState};
pub(crate) use providers::ProviderModels;
pub(crate) use recovery::{setup_needed, SetupNeeded, MODEL_NOT_CHOSEN};
pub(crate) use replay::{OlderTranscript, OpenedSession, ReplayedItem};
pub(crate) use review::{ReviewCall, ReviewEnd, ReviewReply};
pub(crate) use sessions::{ExportDestination, SessionCall, SessionReply};
pub(crate) use settings::{MemoriesState, SettingsCall, SettingsReply, Warning, WarningSource};
pub(crate) use side::{OpenedSide, SidebarSession};
use start::Start;
pub(crate) use status::{SessionStatus, UsageSummary};
pub(crate) use steering::SteerOutcome;
pub(crate) use subagents::{NavigationAgent, SubagentsCall, SubagentsReply};

/// What the chat widget is told: the turn's progress, and what the
/// commands it asked for found.
#[derive(Debug)]
pub(crate) enum TurnUpdate {
    Mentions {
        session_id: Option<AgentSessionId>,
        catalog: crate::mentions::Catalog,
    },
    MentionTasks {
        session_id: Option<AgentSessionId>,
        query: String,
        candidates: Vec<crate::bottom_pane::mentions::Candidate>,
    },
    Started,
    RestoreElapsed(u128),
    ReasoningStarted(AgentReasoningId),
    ReasoningDelta {
        reasoning_id: AgentReasoningId,
        delta: String,
    },
    ReasoningCompleted {
        reasoning_id: AgentReasoningId,
        duration_millis: u64,
    },
    /// The turn's thinking time, for the status line.
    Reasoning(AgentReasoningSnapshot),
    MessageDelta(String),
    MessageCompleted,
    PlanDelta(String),
    PlanCompleted,
    PatchPreview {
        call_id: String,
        preview: hanafubuki_agent::AgentPatchPreview,
    },
    ToolStarted {
        user_shell: bool,
        call_id: String,
        name: String,
        subject: Option<String>,
    },
    /// The call finished; what it shows follows as `ToolDisplayed`.
    ToolCompleted {
        call_id: String,
        is_error: bool,
    },
    /// What a finished call shows, read off the interface's thread; `None`
    /// when it could not be read.
    ToolDisplayed {
        call_id: String,
        display: Option<AgentToolCallDisplay>,
    },
    /// Output of the process a call started, as it streams: terminal text
    /// (a PTY's as its screen's rows), after a gap when `truncated`.
    ToolOutput {
        call_id: String,
        text: String,
        truncated: bool,
    },
    ToolExecution {
        call_id: String,
        status: hanafubuki_agent::AgentExecutionProgressStatus,
        exit_code: Option<i32>,
    },
    ApprovalRequested(ApprovalRequest),
    /// Answered, by the person or by a policy; its overlay closes.
    ApprovalResolved(ApprovalRequestId),
    AsyncQuestions(String, Vec<hanafubuki_agent::AgentAsyncQuestion>),
    UserInputRequested(AgentUserInputRequest),
    UserInputResolved(AgentUserInputRequestId),
    /// What became of the steering message `id` the chat sent.
    Steered {
        id: u64,
        outcome: SteerOutcome,
    },
    /// The turn took the steering it was sent through this sequence.
    SteeringConsumed(u64, Vec<String>),
    /// A message that was to start a turn reached none: it goes back to
    /// the composer.
    Undelivered(crate::user_message::UserMessage),
    Retry(String),
    Ended(TurnEnd),
    /// A call into the Agent failed.
    Error(String),
    /// What a command says that is neither a failure nor an answer: which
    /// Agent the interface is driving, for one.
    Notice(String),
    /// What the session's background work reported, one line per event: a
    /// woken turn opens with it.
    BackgroundUpdates(Vec<String>),
    /// The interface now shows this session: a new one, or one reopened
    /// with its transcript.
    SessionOpened(OpenedSession),
    ModelList(model_list::ModelListUpdate),
    ModelChanged(String),
    /// What `/effort` offers.
    EffortChoices(EffortChoices),
    /// The session's reasoning effort is now this one (`None`: the
    /// Provider's default).
    EffortChanged(Option<ModelReasoningEffort>),
    /// A step of the effort left it as it was, for this reason.
    EffortUnchanged(String),
    /// What `/role` offers.
    RoleChoices(RoleChoices),
    /// The session's role is now this one (`None` for `default`).
    RoleChanged(Option<String>),
    ModeChanged(AgentSessionMode),
    /// The session's context was compacted: by `/compact`, automatically
    /// or in the background.
    Work(WorkSnapshot),
    /// The hierarchical compression failed for a request: the turn goes on
    /// with the full history.
    CompressionFailed(String),
    /// The Provider refused a request as too long, and the session's model
    /// is taken to have a window of this many tokens from now on.
    ContextWindowLearned(u64),
    /// What was learned of `model` was forgotten (`forgotten`: whether
    /// there was anything).
    LearnedModelFactsForgotten {
        model: String,
        forgotten: bool,
    },
    StatusReport(Box<StatusReport>),
    ContextReport(Box<AgentSessionContext>),
    ProviderModels(ProviderModels),
    Mcp(McpReply),
    Skills(SkillCatalogSnapshot),
    Session(SessionReply),
    /// What `/warnings` and `/memories` asked for.
    Settings(SettingsReply),
    /// What the status line and the terminal title show of the session.
    SessionStatus(Box<SessionStatus>),
    Review(ReviewReply),
    Goal(GoalReply),
    Hooks(HooksReply),
    Plugins(PluginsReply),
    Subagents(SubagentsReply),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TurnEnd {
    Completed,
    Interrupted,
    Failed(String),
}

/// The outcome of a call into the Agent that ran as a task.
pub(crate) enum AgentReply {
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
    TurnAccepted(AgentTurnAccepted),
    TurnRejected(String),
    Failed(String),
    /// The session the interface now shows: one reopened, or none yet.
    SessionOpened(OpenedSession),
    /// The session the first message (or a command) asked for exists.
    SessionCreated(AgentSessionId),
    SessionNotCreated(String),
    /// What a command found, for the chat to show as it is.
    Update(Box<TurnUpdate>),
    /// What the session's status reads once, at open.
    StatusLoaded {
        session_id: AgentSessionId,
        permission_mode: Option<AgentPermissionMode>,
        goal: Option<AgentGoal>,
    },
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
    /// The session's woken turn was submitted: started with the events it
    /// delivers, or not (nothing was left to deliver), or refused.
    WakeTurn(Result<Option<AgentWakeTurnAccepted>, String>),
}

/// A peer this interface reached, and the backend that reaches it.
pub(crate) struct ReachedPeer {
    pub(crate) url: String,
    pub(crate) backend: Arc<dyn backend::AgentBackend>,
}

pub(crate) struct AgentBridge {
    mention_search: Arc<std::sync::atomic::AtomicU64>,
    /// The standalone runtime, which moves the working directory (`/cd`).
    runtime: Arc<AgentRuntime>,
    /// This machine's Agent. It stays while the calls below are moved onto
    /// `backend`, which is where a remote session's go.
    agent: AgentHandle,
    /// Where the session the interface drives lives: this machine's Agent, or
    /// one the `remote` row reaches.
    backend: Arc<dyn backend::AgentBackend>,
    /// Each peer this interface has reached, and the backend it reached it
    /// by: the peer's session ids are mapped to this interface's by that
    /// backend, so reaching the same peer again reuses it rather than
    /// starting from ids that mean nothing.
    peers: Vec<ReachedPeer>,
    slot: AgentSlot,
    /// The session the interface drives, once there is one.
    session_id: Option<AgentSessionId>,
    /// The model of the sessions the interface creates, in place of the
    /// model policy's (`-m`).
    model: Option<String>,
    /// The role of the sessions the interface creates (`--role`).
    role: Option<String>,
    /// The name `/clear NAME` gives the session the next message creates.
    pending_title: Option<String>,
    pending_permissions: (
        Option<AgentPermissionMode>,
        Option<hanafubuki_agent::AgentSandboxMode>,
    ),
    /// While a session is being created: what was asked meanwhile, in
    /// order, carried out once it exists.
    creating: Option<Vec<Op>>,
    app_event_tx: AppEventSender,
    turn: Option<AgentTurnAccepted>,
    /// A turn was submitted and has not ended; `turn` is unknown until the
    /// submission is accepted.
    turn_running: bool,
    /// The transcript items a reopened session replays, and each earlier
    /// page holds.
    page_size: usize,
    /// Dropped to cancel the MCP login waiting for the browser.
    mcp_login: Option<oneshot::Sender<()>>,
    status: status::StatusCache,
    /// The review that runs, if one does.
    review: Option<review::RunningReview>,
    /// The latest denials of automatic review, for `/approve`.
    denials: permissions::RecentDenials,
    /// The worktree the next session the interface creates is bound to
    /// (`/worktree`'s new conversation).
    pending_worktree: Option<PathBuf>,
    /// A `/cd` typed against a peer before its session existed. A peer's
    /// workspace belongs to a session, so there is nothing to move yet; the
    /// path waits here and is applied once the session is created. Memory,
    /// not configuration: it is what this connection asked for, not a
    /// property of the deployment.
    pending_remote_workspace: Option<PathBuf>,
    /// What the session's subagents ask, shown as the session's.
    children: children::ChildRequests,
    /// The peer's approvals, which its decider waits on while the person
    /// decides here.
    peer_approvals: Arc<approvals::PeerApprovals>,
    /// The peer's questions, which its answerer waits on the same way.
    peer_questions: Arc<approvals::PeerQuestions>,
    /// The journal of the subagent this bridge shows, followed.
    following: Option<subagents::Following>,
    /// While the session's woken turn is being submitted: what was asked
    /// meanwhile, in order, carried out once it is answered.
    waking: Option<Vec<Op>>,
    /// The session was woken while a review ran, or its woken turn was
    /// refused: tried again when a review or a compaction ends.
    missed_wake: bool,
    pub(crate) watch_only: bool,
}

impl AgentBridge {
    pub(crate) fn new(
        runtime: Arc<AgentRuntime>,
        agent: AgentHandle,
        model: Option<String>,
        role: Option<String>,
        app_event_tx: AppEventSender,
    ) -> Self {
        Self::with_backend(
            runtime.clone(),
            agent.clone(),
            model,
            role,
            app_event_tx,
            Arc::new(backend::Local::new(agent, runtime.clone())),
        )
    }

    /// The bridge over `backend`, which is this machine's Agent by default
    /// and may instead be the same Agent reached over the app-server
    /// protocol in this process.
    pub(crate) fn with_backend(
        runtime: Arc<AgentRuntime>,
        agent: AgentHandle,
        model: Option<String>,
        role: Option<String>,
        app_event_tx: AppEventSender,
        backend: Arc<dyn backend::AgentBackend>,
    ) -> Self {
        Self {
            mention_search: Default::default(),
            slot: runtime.slot().clone(),
            runtime,
            backend,
            peers: Vec::new(),
            agent,
            session_id: None,
            model,
            role,
            pending_title: None,
            pending_permissions: (None, None),
            creating: None,
            app_event_tx,
            turn: None,
            turn_running: false,
            page_size: commands::REPLAYED_ITEMS,
            mcp_login: None,
            status: status::StatusCache::default(),
            review: None,
            denials: permissions::RecentDenials::default(),
            pending_worktree: None,
            pending_remote_workspace: None,
            children: children::ChildRequests::default(),
            peer_approvals: Arc::new(approvals::PeerApprovals::default()),
            peer_questions: Arc::new(approvals::PeerQuestions::default()),
            following: None,
            waking: None,
            missed_wake: false,
            watch_only: false,
        }
    }

    pub(crate) fn session_id(&self) -> Option<AgentSessionId> {
        self.session_id
    }

    #[cfg(test)]
    pub(crate) fn set_page_size(&mut self, page_size: usize) {
        self.page_size = page_size;
    }

    /// Carries out what the interface asked; what it leads to arrives as
    /// events and replies.
    pub(crate) fn submit(&mut self, op: Op) -> Option<TurnUpdate> {
        if self.watch_only {
            return Some(TurnUpdate::Error(
                "This subagent is controlled by its parent.".into(),
            ));
        }
        if let Some(waiting) = self.creating.as_mut().or(self.waking.as_mut()) {
            waiting.push(op);
            return None;
        }
        match op {
            Op::UserInput(message) => match (self.session_id, self.turn_running) {
                (None, _) => {
                    self.create_session(vec![Op::UserInput(message)]);
                    None
                }
                (Some(session_id), false) => {
                    self.start_turn(session_id, Start::Message(message));
                    None
                }
                // A subagent's turn the chat has not heard of yet.
                (Some(_), true) => self.steer(None, message),
            },
            Op::UserShellCommand(command) => match (self.session_id, self.turn_running) {
                (None, _) => {
                    self.create_session(vec![Op::UserShellCommand(command)]);
                    None
                }
                (Some(session_id), false) => {
                    self.start_turn(session_id, Start::ShellCommand(command));
                    None
                }
                (Some(_), true) => {
                    let Some(turn) = self.turn else {
                        return Some(start::undelivered_command(&command));
                    };
                    let sink = self.sink();
                    self.spawn(move |agent| async move {
                        agent
                            .run_user_shell_command_in_turn(turn, command, sink)
                            .await?;
                        Ok(None)
                    });
                    None
                }
            },
            Op::Steer { id, message } => self.steer(Some(id), message),
            Op::EnsureSession => {
                if self.session_id.is_none() {
                    self.create_session(Vec::new());
                }
                None
            }
            // No turn runs while a review does.
            Op::Interrupt if self.review_running() => self.review_call(ReviewCall::Cancel),
            Op::Interrupt => {
                let turn = self.turn?;
                let backend = self.backend.clone();
                self.spawn(move |_agent| async move {
                    backend
                        .cancel_turn(turn.session_id, turn.turn_id, turn.generation)
                        .await
                        .map(|_| None)
                        .map_err(|error| format!("the turn was not interrupted: {error}"))
                });
                None
            }
            Op::Approval {
                request_id,
                decision,
            } => {
                if let Some(answered) = self.peer_approvals.answer(request_id.value(), decision) {
                    return answered;
                }
                if let Some(answered) = self.resolve_child_approval(request_id, decision) {
                    return answered;
                }
                let turn = self.turn?;
                // The answer may go to a peer, so it is sent as a call and
                // its refusal comes back as a reply rather than here.
                let backend = self.backend.clone();
                self.spawn_with(move |runtime| async move {
                    let _ = runtime;
                    backend
                        .resolve_approval(
                            turn.session_id,
                            turn.turn_id,
                            turn.generation,
                            request_id,
                            decision,
                        )
                        .await
                        .map_err(|error| format!("the approval was not answered: {error}"))
                });
                None
            }
            Op::UserInputAnswer {
                request_id,
                answers,
            } => {
                if self.peer_questions.is_waiting(request_id.value()) {
                    return self
                        .peer_questions
                        .answer(request_id.value(), answers)
                        .flatten();
                }
                let answers = match self.resolve_child_question(request_id, answers) {
                    Ok(answered) => return answered,
                    Err(answers) => answers,
                };
                let turn = self.turn?;
                let backend = self.backend.clone();
                self.spawn_with(move |runtime| async move {
                    let _ = runtime;
                    backend
                        .resolve_user_input(
                            turn.session_id,
                            turn.turn_id,
                            turn.generation,
                            request_id,
                            answers,
                        )
                        .await
                        .map_err(|error| format!("the answer was not taken: {error}"))
                });
                None
            }
            Op::Command(command) => self.command(command),
        }
    }

    pub(crate) fn reply(&mut self, reply: AgentReply) -> Option<TurnUpdate> {
        match reply {
            AgentReply::RemoteConnected { backend, reached } => {
                Some(self.connected(backend, reached))
            }
            AgentReply::PeerApproval {
                session_id,
                request,
            } => approvals::show(self.session_id, self.backend.label(), session_id, *request),
            AgentReply::PeerQuestion {
                session_id,
                request,
            } => approvals::show_question(self.session_id, session_id, *request),
            AgentReply::TurnAccepted(turn) => {
                self.turn = Some(turn);
                None
            }
            AgentReply::TurnRejected(message) => {
                self.turn_running = false;
                Some(TurnUpdate::Ended(TurnEnd::Failed(message)))
            }
            AgentReply::Failed(message) => Some(TurnUpdate::Error(message)),
            AgentReply::ConnectionLost => {
                // The turn is still running on the peer, but this side cannot
                // follow it any more. Ending it here is what stops the
                // interface waiting — the "Working …" line, and the commands a
                // running turn refuses, `/remote` above all — so the session
                // can be taken back over. Nothing is cancelled on the peer.
                self.turn = None;
                self.turn_running = false;
                Some(TurnUpdate::Ended(TurnEnd::Interrupted))
            }
            AgentReply::SessionCreated(session_id) => {
                if let Err(message) = self.apply_pending_permissions(session_id) {
                    return self.reply(AgentReply::SessionNotCreated(message));
                }
                if let Err(message) = self.apply_pending_remote_workspace(session_id) {
                    return self.reply(AgentReply::SessionNotCreated(message));
                }
                self.session_id = Some(session_id);
                self.load_session_status();
                for op in self.creating.take().unwrap_or_default() {
                    if let Some(update) = self.submit(op) {
                        self.app_event_tx
                            .send(AppEvent::AgentReply(AgentReply::Update(Box::new(update))));
                    }
                }
                None
            }
            // A message waiting for the session started no turn.
            AgentReply::SessionNotCreated(message) => match self.not_created(&message) {
                Some(waiting)
                    if waiting
                        .iter()
                        .any(|op| matches!(op, Op::UserInput(_) | Op::UserShellCommand(_))) =>
                {
                    Some(TurnUpdate::Ended(TurnEnd::Failed(message)))
                }
                _ => Some(TurnUpdate::Error(message)),
            },
            AgentReply::SessionOpened(opened) => {
                if opened.session_id.is_some() {
                    self.pending_worktree = None;
                }
                self.session_id = opened.session_id;
                self.turn = None;
                self.turn_running = false;
                self.load_session_status();
                // Its subagents may still work, and ask.
                if !self.watch_only {
                    self.read_child_requests();
                }
                Some(TurnUpdate::SessionOpened(opened))
            }
            AgentReply::Update(update) => match *update {
                TurnUpdate::Mentions { session_id, .. }
                | TurnUpdate::MentionTasks { session_id, .. }
                    if session_id != self.session_id =>
                {
                    None
                }
                // The interface has moved to another session since.
                TurnUpdate::SessionStatus(status) if Some(status.session_id) != self.session_id => {
                    None
                }
                TurnUpdate::ModelChanged(model) => {
                    self.send_session_status();
                    Some(TurnUpdate::ModelChanged(model))
                }
                TurnUpdate::RoleChanged(role) => {
                    self.send_session_status();
                    Some(TurnUpdate::RoleChanged(role))
                }
                TurnUpdate::EffortChanged(effort) => {
                    self.send_session_status();
                    Some(TurnUpdate::EffortChanged(effort))
                }
                TurnUpdate::Goal(reply) => self.goal_reply(reply),
                // The modes the Agent now holds are the status line's, read
                // once the write came back rather than before it.
                TurnUpdate::Session(SessionReply::PermissionModeSet(mode)) => {
                    self.status.permission_mode = Some(mode);
                    self.send_session_status();
                    Some(*update)
                }
                TurnUpdate::Session(SessionReply::PresetSet(mode, _)) => {
                    self.status.permission_mode = Some(mode);
                    self.send_session_status();
                    Some(*update)
                }
                // `/cd` moved: the status line's branch is the new root's.
                TurnUpdate::Session(reply) if reply.working_directory().is_some() => {
                    self.send_session_status();
                    Some(TurnUpdate::Session(reply))
                }
                update => Some(update),
            },
            AgentReply::StatusLoaded {
                session_id,
                permission_mode,
                goal,
            } => self.status_loaded(session_id, permission_mode, goal),
            AgentReply::ReviewEnded(end) => self.review_ended(end),
            // The interface has moved to another session since.
            AgentReply::ToolDisplayed { session_id, .. } if Some(session_id) != self.session_id => {
                None
            }
            AgentReply::ToolDisplayed {
                call_id, display, ..
            } => Some(TurnUpdate::ToolDisplayed { call_id, display }),
            AgentReply::EnteredWorktree(entered) => self.entered_worktree(entered),
            AgentReply::WakeTurn(accepted) => self.woken(accepted),
        }
    }

    /// When the Agent stopped (a kernel fault) during a turn or a review,
    /// their events and replies stop with it: they are told they failed.
    pub(crate) fn status_changed(&mut self) -> Option<TurnUpdate> {
        let status = self.slot.status();
        let running = matches!(status.availability, AgentAvailability::Running)
            && status.generation == self.agent.generation();
        if running || !(self.turn_running || self.review_running()) {
            return None;
        }
        let message = match status.availability {
            AgentAvailability::Faulted { reason, .. } => {
                format!("the Agent stopped after an internal error: {reason}")
            }
            _ => "the Agent stopped".to_string(),
        };
        if self.review_running() {
            return self.review_ended(ReviewEnd::Failed(message));
        }
        Some(self.ended(TurnEnd::Failed(message)))
    }

    fn ended(&mut self, end: TurnEnd) -> TurnUpdate {
        self.turn = None;
        self.turn_running = false;
        self.send_session_status();
        self.reshow_child_requests();
        TurnUpdate::Ended(end)
    }

    /// Runs a call on the Agent's runtime; its failure comes back as a
    /// reply.
    fn spawn<F>(&self, call: impl FnOnce(AgentHandle) -> F)
    where
        F: std::future::Future<Output = Result<Option<AgentReply>, String>> + Send + 'static,
    {
        let app_event_tx = self.app_event_tx.clone();
        let call = call(self.agent.clone());
        self.agent.runtime().handle().spawn(async move {
            match call.await {
                Ok(Some(reply)) => app_event_tx.send(AppEvent::AgentReply(reply)),
                Ok(None) => {}
                Err(message) => {
                    app_event_tx.send(AppEvent::AgentReply(AgentReply::Failed(message)))
                }
            }
        });
    }

    /// Runs a call that needs no handle of its own — a backend's, which may
    /// be a peer's — on this process's runtime, reporting a refusal as a
    /// reply. The runtime is given so a caller can spawn what it must.
    fn spawn_with<F, Fut>(&self, call: F)
    where
        F: FnOnce(Arc<tokio::runtime::Handle>) -> Fut + Send + 'static,
        Fut: std::future::Future<Output = Result<(), String>> + Send + 'static,
    {
        let app_event_tx = self.app_event_tx.clone();
        let handle = self.agent.runtime().handle();
        let runtime = Arc::new(handle.clone());
        handle.spawn(async move {
            if let Err(message) = call(runtime).await {
                app_event_tx.send(AppEvent::AgentReply(AgentReply::Failed(message)));
            }
        });
    }

    /// Where a call's events go. A subagent this bridge follows has every
    /// event of its own from its journal, so a call's copies, which would
    /// show (and end) its turn twice, are dropped.
    fn sink(&self) -> Arc<dyn AgentEventSink> {
        match self.following {
            Some(_) => Arc::new(DiscardSink),
            None => Arc::new(EventSink(self.app_event_tx.clone())),
        }
    }
}
