// Modified from OpenAI Codex rust-v0.93.0 (Apache-2.0).

//! What the app loop is told: the terminal's input, what the Agent said,
//! and the actions the widgets ask of the app or of the Agent.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::Instant;

use parking_lot::Mutex;

use hanafubuki_agent_approval::{ApprovalRequestId, ApprovalUserDecision};
use hanafubuki_agent_client_types::AgentBackgroundEvent;
use hanafubuki_agent_session_types::{
    AgentEvent, AgentSessionId, AgentSessionMode, AgentUserInputAnswer, AgentUserInputRequestId,
};
use ratatui::crossterm::event::{KeyEvent, MouseEvent};

use crate::user_message::UserMessage;

use hanafubuki_agent_settings_types::{AgentTuiPreferences, AgentTuiPreferencesPatch};

use crate::agent_bridge::{
    AgentReply, EffortCall, GoalCall, HooksCall, McpCall, PluginsCall, ReviewCall, SessionCall,
    SettingsCall, SubagentsCall,
};
use crate::app::WorkspaceEvent;
use crate::appearance::AppearanceEvent;
use crate::commands::CommandStep;
use crate::file_search::FileMatch;
use crate::history_cell::HistoryCell;
use crate::streaming::controller::{Consolidation, StreamUpdate};

pub(crate) enum AppEvent {
    Startup(Box<crate::interface::Change>),
    Peer(Arc<dyn crate::TuiBackend>, Box<AppEvent>),
    UiCommandsChanged,
    Trajectory(Box<crate::plugins::trajectory::Event>),
    ConfirmForceRestart(u32),
    RestartLocalDaemon(u32, crate::DaemonRestart),
    ExtensionsOffline,
    ExtensionsChanged,
    StatusWidgetsChanged,
    StatusWidgetsCatalog(
        uuid::Uuid,
        Result<hanafubuki_agent_app_server_protocol::extensions::StatusWidgetCatalog, String>,
    ),
    /// The server's settings (settings and TUI preferences) changed on
    /// another connection: read them again when `revision` is newer than
    /// the last one handled. A zero revision is handled every time.
    SettingsChanged {
        revision: u64,
    },
    /// The server's interface state changed on another connection: read it
    /// again when `revision` is newer than the last one handled. A zero
    /// revision is handled every time.
    InterfaceChanged {
        revision: u64,
    },
    ExtensionCatalog(
        uuid::Uuid,
        Result<hanafubuki_agent_app_server_protocol::extensions::ActionCatalog, String>,
    ),
    ExtensionSelection(Arc<crate::commands::Choice>, String, String),
    ExtensionContinue(
        Arc<crate::commands::Choice>,
        hanafubuki_agent_app_server_protocol::extensions::ActionContinuation,
    ),
    UiCommand(Arc<crate::commands::Choice>, String),
    ExtensionResult(
        Arc<crate::commands::Choice>,
        uuid::Uuid,
        Result<hanafubuki_agent_ui_host::ActionOutcome, String>,
    ),
    Key(KeyEvent, Instant),
    Paste(String),
    /// The pointer, reported while a transcript view captures it.
    Mouse(MouseEvent),
    /// The terminal changed size, or must be drawn again.
    Redraw,
    /// Draw no later than this.
    ScheduleFrame(Instant),
    /// Input was queued: it wakes the loop's blocking wait, which the input
    /// queue leads. The loop never handles it.
    InputQueued,
    /// An event of the session's turns, as the Agent emitted it.
    Agent(Box<AgentEvent>),
    ComposerPredictionReady(
        hanafubuki_agent_session_types::AgentComposerPredictionRequest,
        Option<hanafubuki_agent_session_types::AgentComposerPrediction>,
    ),
    ComposerPredictionCancel(hanafubuki_agent_session_types::AgentComposerPredictionRequest),
    /// The Agent's slot changed state (stopped, faulted, restarted).
    AgentStatusChanged,
    /// A call into the Agent finished.
    AgentReply(AgentReply),
    /// What the Agent tells of the sessions' background work.
    AgentBackground(AgentBackgroundEvent),
    /// Something for the Agent to do.
    Op(Op),
    InsertHistoryCell(Box<dyn HistoryCell>),
    TurnNote(crate::history_cell::PlainHistoryCell),
    SelectionAction(Box<AppEvent>),
    QueuedAction(Arc<QueuedCommand>, Box<AppEvent>),
    CommandSettled(uuid::Uuid),
    ReportReply(&'static str, uuid::Uuid, AgentReply),
    CommandReport(&'static str, Box<dyn HistoryCell>),
    /// An entry that changes in place, at its start: the transcript shows
    /// it from now on, and Scrollback's tail keeps it until it completes.
    InsertLiveEntry(Arc<dyn HistoryCell>),
    /// A live entry completed: Scrollback's tail may write it.
    LiveEntryCompleted(Arc<dyn HistoryCell>),
    /// A stream committed rows, or its tail changed (`streaming`).
    StreamUpdate(StreamUpdate),
    /// A stream ended: its cells give way to the one of its Markdown.
    ConsolidateStream(Consolidation),
    /// The `@` token being typed changed; an empty query ends the search.
    StartFileSearch(String),
    RecordMention(String),
    RecordCommand(String),
    /// The best files for `query` so far.
    FileSearchResult {
        key: u64,
        query: String,
        matches: Vec<FileMatch>,
    },
    /// The composer's first Ctrl+R: read what the person sent in the
    /// Agent's sessions.
    ReadRecentMessages,
    /// What was read, newest first (none when the read failed).
    RecentMessagesRead(Vec<UserMessage>),
    /// Ctrl+G: edit the composer's draft in the external editor.
    ExternalEditor,
    Maintenance(crate::commands::maintenance::Event),
    /// Ctrl+V: attach the clipboard's image to the composer's draft.
    PreviewAttachment(
        uuid::Uuid,
        Box<hanafubuki_agent_session_types::AgentImageAttachmentRef>,
    ),
    AttachmentPreview(uuid::Uuid, Option<Box<crate::sidebar_files::ImagePreview>>),
    ReadPaste(crate::clipboard::reading::Job),
    PasteReady(
        crate::clipboard::reading::Slot,
        Box<crate::clipboard::reading::Outcome>,
    ),
    /// `/resume`: the sessions to pick from.
    OpenResumePicker,
    ResumePickerReply(uuid::Uuid, crate::resume_picker::Reply),
    /// `/raw`: on, off, or (`None`) toggled.
    SetRawOutput(Option<bool>),
    /// What a slash command asks of the app itself.
    Command(AppCommand),
    /// `/theme`, `/statusline`, `/title`: a change, for this run or saved.
    Appearance(AppearanceEvent),
    /// A slash command's next view, asked by one of its views.
    CommandStep(CommandStep),
    /// What the second conversation's widgets and bridge sent (the side
    /// conversation, a subagent shown): the number of the conversation,
    /// so a closed one's late events are dropped.
    Second(u64, Box<AppEvent>),
    /// `/side`, `/subagents`, `/agents` and the panes: what the app does
    /// with its conversations.
    Workspace(WorkspaceEvent),
    /// A stream queued rows: the commit ticks run until no conversation
    /// has a row queued.
    StartCommitAnimation,
    CommitTick,
    Exit,
}

/// What a slash command asks of the app: the clipboard, the transcript,
/// the screen, the composer's submission, the resume picker.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AppCommand {
    /// Copies the text to the clipboard and says so.
    Copy(String),
    /// Owned mode: select mode in the transcript, to copy with the keys.
    SelectTranscript,
    /// A message submitted from the composer resumes following its conversation.
    FollowLatest,
    /// `/clear`: the terminal's scrollback and screen (terminal mode) or
    /// the transcript (owned mode) are cleared.
    ClearScreen,
    /// Submits the text as the person's message.
    Submit(String),
    /// `/resume TEXT`: the session with this id, else the one session with
    /// this title, else the picker searching for it.
    ResumeNamed(String),
    /// Runs the text as if it were typed and sent: a command, or a message
    /// (a preset). The settings center closes first.
    Replay(String),
    /// Saves the keymap's or the presets' change into `[tui]` and applies
    /// it, then says the message, or why it was not saved.
    SavePreferences(AgentTuiPreferencesPatch, String),
    /// A [`Self::SavePreferences`] written: `[tui]` as the layers resolve
    /// it after the write, or why it was not written.
    PreferencesSaved {
        patch: AgentTuiPreferencesPatch,
        message: String,
        saved: Result<AgentTuiPreferences, String>,
    },
    /// A write of `[tui]` settings by key (`/raw`, the theme, the status
    /// line, the title) done: `[tui]` as the layers then resolve it, or why
    /// it was not written; `shadowed` when a layer above the user's file
    /// keeps another value.
    TuiSettingsWritten {
        message: String,
        written: Result<AgentTuiPreferences, String>,
        shadowed: bool,
    },
    /// Hides the warning with this key (`Warning::key`) for the run.
    DismissWarning(String),
    /// Expands every thinking the conversation shows, or collapses
    /// them all when all are expanded.
    ToggleThinking,
    ToggleVim,
}

/// The widgets' requests of the Agent, which the bridge turns into calls.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Op {
    /// A message from the person that starts a turn.
    UserInput(UserMessage),
    QueueInput {
        id: String,
        message: UserMessage,
        shell: bool,
    },
    ReleaseInput {
        id: String,
        recall: Option<UserMessage>,
    },
    /// A command the person typed after `!`, which runs as a turn of its
    /// own with no model.
    UserShellCommand(String),
    ShellInTurn {
        turn: hanafubuki_agent_session_types::AgentTurnAccepted,
        message: UserMessage,
    },
    /// A message that steers the running turn; `id` names it in the answer
    /// (`TurnUpdate::Steered`).
    Steer {
        turn: Option<hanafubuki_agent_session_types::AgentTurnAccepted>,
        id: u64,
        message: UserMessage,
    },
    Interrupt,
    InterruptTurn(hanafubuki_agent_session_types::AgentTurnAccepted),
    Approval {
        request_id: ApprovalRequestId,
        decision: ApprovalUserDecision,
    },
    UserInputAnswer {
        request_id: AgentUserInputRequestId,
        answers: Vec<AgentUserInputAnswer>,
    },
    Command(AgentCommand),
    /// A command that needs a session runs next: one is created first when
    /// there is none.
    EnsureSession,
}

/// What the slash commands ask of the Agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AgentCommand {
    Resume(AgentSessionId),
    Compact,
    /// The models `/model`'s view numbered `listing` offers: every enabled
    /// Provider's (`provider_ids` `None`), or these Providers' again.
    ListModels {
        listing: u64,
        provider_ids: Option<Vec<String>>,
    },
    SetModel {
        provider_id: String,
        model: String,
    },
    /// `/model forget`: what the Provider's refusals taught of the
    /// session's model is forgotten.
    ForgetLearnedModelFacts,
    /// The session's reasoning effort: what `/effort` offers, or set.
    Effort(EffortCall),
    SetMode(AgentSessionMode),
    /// `session/control`: who may write the session besides reading it.
    SetControl(hanafubuki_agent_app_server_protocol::payload::SessionControlMode),
    EnterPlan(crate::user_message::UserMessage),
    ShowPlan(hanafubuki_agent_session_types::AgentMessageId),
    ImplementPlan(
        hanafubuki_agent_session_types::AgentPlanImplementationRequest,
        hanafubuki_agent_app_server_protocol::plan::PlanTarget,
    ),
    /// The roles `/role` offers.
    ListRoles,
    SetRole(String),
    Diff,
    ReadReport(&'static str, uuid::Uuid, Box<AgentCommand>),
    Status(uuid::Uuid),
    InspectThread(uuid::Uuid, hanafubuki_agent_contracts::AgentThreadTarget),
    /// What `/context` shows: the session's last request, group by group.
    Context(uuid::Uuid),
    /// The models of the Provider with this id.
    ProviderModels(String),
    Mcp(McpCall),
    Skills,
    LoadMentions,
    SearchMentionTasks(String),
    Session(SessionCall),
    Review(ReviewCall),
    Goal(GoalCall),
    Hooks(HooksCall),
    Plugins(PluginsCall),
    Settings(SettingsCall),
    Subagents(SubagentsCall),
}

/// A queued command follows its selection and asynchronous replies. Dropping
/// the last sender wakes the original conversation on success or cancellation.
#[derive(Debug)]
pub(crate) struct QueuedCommand {
    pub(crate) id: uuid::Uuid,
    sender: AppEventSender,
}

impl Drop for QueuedCommand {
    fn drop(&mut self) {
        self.sender.send(AppEvent::CommandSettled(self.id));
    }
}

/// The app loop's channel, as the widgets and the Agent's sinks hold it.
#[derive(Clone, Debug)]
pub(crate) struct AppEventSender {
    app_event_tx: Sender<AppEvent>,
    input_tx: Option<Sender<AppEvent>>,
    /// Whether input has been queued without a wake behind it yet.
    input_wake: Arc<AtomicBool>,
    /// The frame the whole app has asked for but not drawn: one deadline,
    /// however many requests reached it.
    frame_at: Arc<Mutex<Option<Instant>>>,
    commit_tick_pending: Arc<Mutex<bool>>,
    /// The newest server settings revision queued but not yet handled: a
    /// later notice updates it instead of queueing a second read.
    settings_revision: Arc<Mutex<Option<u64>>>,
    /// The newest interface state revision queued but not yet handled.
    interface_revision: Arc<Mutex<Option<u64>>>,
    /// The second conversation's number: what it sends arrives wrapped in
    /// [`AppEvent::Second`].
    second: Option<u64>,
    pub(crate) from_selection: bool,
    pub(crate) queued: Option<Arc<QueuedCommand>>,
    report: Option<(&'static str, uuid::Uuid)>,
    peer: Option<std::sync::Weak<dyn crate::TuiBackend>>,
}

impl AppEventSender {
    pub(crate) fn new(app_event_tx: Sender<AppEvent>) -> Self {
        Self::with_input(app_event_tx, None)
    }

    pub(crate) fn with_input(
        app_event_tx: Sender<AppEvent>,
        input_tx: Option<Sender<AppEvent>>,
    ) -> Self {
        Self {
            app_event_tx,
            input_tx,
            input_wake: Arc::new(AtomicBool::new(false)),
            frame_at: Arc::new(Mutex::new(None)),
            commit_tick_pending: Arc::new(Mutex::new(false)),
            settings_revision: Arc::new(Mutex::new(None)),
            interface_revision: Arc::new(Mutex::new(None)),
            peer: None,
            from_selection: false,
            queued: None,
            report: None,
            second: None,
        }
    }

    pub(crate) fn for_peer(
        &self,
        peer: std::sync::Weak<crate::agent_bridge::backend::Remote>,
    ) -> Self {
        Self {
            peer: Some(peer),
            ..self.untagged()
        }
    }
    pub(crate) fn for_backend(&self, backend: &std::sync::Arc<dyn crate::TuiBackend>) -> Self {
        Self {
            peer: backend
                .is_remote()
                .then(|| std::sync::Arc::downgrade(backend)),
            ..self.clone()
        }
    }

    pub(crate) fn peer_session(
        &self,
        wire: u64,
    ) -> Option<hanafubuki_agent_session_types::AgentSessionId> {
        match &self.peer {
            Some(peer) => Some(peer.upgrade()?.display_session_id(wire)),
            None => Some(hanafubuki_agent_session_types::AgentSessionId::new(wire)),
        }
    }

    pub(crate) fn is_second(&self) -> bool {
        self.second.is_some()
    }

    pub(crate) fn for_queued_command(&self, id: uuid::Uuid) -> Self {
        Self {
            queued: Some(Arc::new(QueuedCommand {
                id,
                sender: self.clone(),
            })),
            ..self.clone()
        }
    }

    pub(crate) fn unqueued(&self) -> Self {
        Self {
            queued: None,
            ..self.clone()
        }
    }

    pub(crate) fn for_selection(&self) -> Self {
        Self {
            from_selection: true,
            ..self.clone()
        }
    }

    pub(crate) fn for_report(&self, name: &'static str, id: uuid::Uuid) -> Self {
        Self {
            report: Some((name, id)),
            ..self.clone()
        }
    }

    /// The sender of the second conversation numbered `id`.
    pub(crate) fn for_second(&self, id: u64) -> Self {
        Self {
            app_event_tx: self.app_event_tx.clone(),
            input_tx: self.input_tx.clone(),
            input_wake: Arc::clone(&self.input_wake),
            frame_at: Arc::clone(&self.frame_at),
            commit_tick_pending: Arc::clone(&self.commit_tick_pending),
            settings_revision: Arc::clone(&self.settings_revision),
            interface_revision: Arc::clone(&self.interface_revision),
            from_selection: self.from_selection,
            queued: None,
            report: self.report,
            peer: self.peer.clone(),
            second: Some(id),
        }
    }

    /// The same channel, for the app's own events: they arrive unwrapped.
    pub(crate) fn untagged(&self) -> Self {
        Self {
            app_event_tx: self.app_event_tx.clone(),
            input_tx: self.input_tx.clone(),
            input_wake: Arc::clone(&self.input_wake),
            frame_at: Arc::clone(&self.frame_at),
            commit_tick_pending: Arc::clone(&self.commit_tick_pending),
            settings_revision: Arc::clone(&self.settings_revision),
            interface_revision: Arc::clone(&self.interface_revision),
            from_selection: self.from_selection,
            queued: None,
            report: self.report,
            peer: self.peer.clone(),
            second: None,
        }
    }

    /// Sends an event to the app loop; once the loop is gone, nothing
    /// listens and the event is dropped.
    pub(crate) fn send(&self, event: AppEvent) {
        match &event {
            AppEvent::SettingsChanged { revision }
                if !queue_revision(&self.settings_revision, *revision) =>
            {
                return;
            }
            AppEvent::InterfaceChanged { revision }
                if !queue_revision(&self.interface_revision, *revision) =>
            {
                return;
            }
            _ => {}
        }
        let scoped = matches!(
            &event,
            AppEvent::Op(_)
                | AppEvent::AgentReply(_)
                | AppEvent::CommandStep(_)
                | AppEvent::Command(_)
                | AppEvent::UiCommand(..)
                | AppEvent::ExtensionSelection(..)
                | AppEvent::ExtensionContinue(..)
                | AppEvent::ExtensionResult(..)
        ) && !matches!(
            &event,
            AppEvent::Op(Op::Command(
                AgentCommand::ListModels { .. } | AgentCommand::ReadReport(..)
            ))
        );
        let event = match (self.report, event) {
            (Some((name, id)), AppEvent::AgentReply(reply)) => {
                AppEvent::ReportReply(name, id, reply)
            }
            (_, AppEvent::CommandReport(_, cell)) if self.from_selection => {
                AppEvent::InsertHistoryCell(cell)
            }
            (
                _,
                event @ (AppEvent::Op(Op::Command(_))
                | AppEvent::AgentReply(_)
                | AppEvent::CommandStep(_)),
            ) if self.from_selection => AppEvent::SelectionAction(Box::new(event)),
            (_, event) => event,
        };
        let event = match self.queued.as_ref().filter(|_| scoped) {
            Some(command) => AppEvent::QueuedAction(command.clone(), Box::new(event)),
            None => event,
        };
        let event = match self.second {
            Some(id) => AppEvent::Second(id, Box::new(event)),
            None => event,
        };
        let event = match &self.peer {
            Some(peer) => {
                let Some(peer) = peer.upgrade() else { return };
                AppEvent::Peer(peer, Box::new(event))
            }
            None => event,
        };
        if let Some(input_tx) = &self.input_tx {
            if is_priority_input(&event) {
                let _ = input_tx.send(event);
                // The loop may be asleep on the ordinary queue: wake it, once
                // per run of input that no wake covers yet.
                if !self.input_wake.swap(true, Ordering::SeqCst) {
                    let _ = self.app_event_tx.send(AppEvent::InputQueued);
                }
                return;
            }
        }
        if matches!(event, AppEvent::CommitTick) {
            let mut pending = self.commit_tick_pending.lock();
            if *pending {
                return;
            }
            *pending = true;
            drop(pending);
        }
        let _ = self.app_event_tx.send(event);
    }

    /// The app's one pending frame deadline, shared by every sender the app
    /// derives, so requests from different widgets coalesce.
    #[cfg(test)]
    pub(crate) fn frame_deadline(&self) -> Arc<Mutex<Option<Instant>>> {
        Arc::clone(&self.frame_at)
    }

    /// The flag [`InputReceiver`](crate::app::InputReceiver) clears when it
    /// takes the wake behind queued input, as the app's loop needs it.
    pub(crate) fn input_wake(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.input_wake)
    }

    /// Takes the deadline the loop has not scheduled yet; the wake that
    /// created it is the loop's to handle.
    pub(crate) fn take_frame_deadline(&self) -> Option<Instant> {
        self.frame_at.lock().take()
    }

    /// Draws no later than `at`: the pending deadline keeps the earliest,
    /// and only the request that creates it wakes the loop.
    pub(crate) fn schedule_frame_at(&self, at: Instant) {
        let mut pending = self.frame_at.lock();
        let wake = match *pending {
            Some(previous) if previous <= at => false,
            Some(_) => {
                *pending = Some(at);
                false
            }
            None => {
                *pending = Some(at);
                true
            }
        };
        drop(pending);
        if wake {
            self.send_schedule_frame(at);
        }
    }

    pub(crate) fn send_schedule_frame(&self, at: Instant) {
        let mut event = AppEvent::ScheduleFrame(at);
        if let Some(id) = self.second {
            event = AppEvent::Second(id, Box::new(event));
        }
        if let Some(peer) = &self.peer {
            let Some(peer) = peer.upgrade() else { return };
            event = AppEvent::Peer(peer, Box::new(event));
        }
        let _ = self.app_event_tx.send(event);
    }

    pub(crate) fn commit_tick_handled(&self) {
        Self::commit_tick_handled_handle(&self.commit_tick_pending);
    }

    /// Takes the newest settings revision a queued notice carries; `None`
    /// when the event did not come through this sender.
    pub(crate) fn take_settings_revision(&self) -> Option<u64> {
        self.settings_revision.lock().take()
    }

    /// Takes the newest interface state revision a queued notice carries.
    pub(crate) fn take_interface_revision(&self) -> Option<u64> {
        self.interface_revision.lock().take()
    }

    pub(crate) fn commit_tick_handled_handle(pending: &Arc<Mutex<bool>>) {
        *pending.lock() = false;
    }
}

fn is_priority_input(event: &AppEvent) -> bool {
    match event {
        AppEvent::Key(..)
        | AppEvent::Paste(_)
        | AppEvent::Mouse(_)
        | AppEvent::Redraw
        | AppEvent::Op(Op::Interrupt | Op::InterruptTurn(_))
        | AppEvent::AgentReply(
            AgentReply::Input(_)
            | AgentReply::PeerApproval { .. }
            | AgentReply::PeerQuestion { .. },
        ) => true,
        AppEvent::Agent(report) if is_control_agent_event(report) => true,
        AppEvent::Peer(_, inner)
        | AppEvent::SelectionAction(inner)
        | AppEvent::QueuedAction(_, inner)
        | AppEvent::Second(_, inner) => is_priority_input(inner),
        _ => false,
    }
}

/// Records `revision` as the one a queued notice stands for. Returns `false`
/// when a notice is already queued: it will read the newest revision, and
/// an older one is dropped.
fn queue_revision(pending: &Mutex<Option<u64>>, revision: u64) -> bool {
    let mut pending = pending.lock();
    match *pending {
        Some(queued) => {
            if revision > queued {
                *pending = Some(revision);
            }
            false
        }
        None => {
            *pending = Some(revision);
            true
        }
    }
}

fn is_control_agent_event(event: &AgentEvent) -> bool {
    matches!(
        event.kind,
        hanafubuki_agent_session_types::AgentEventKind::ApprovalRequested { .. }
            | hanafubuki_agent_session_types::AgentEventKind::UserInputRequested { .. }
    )
}
