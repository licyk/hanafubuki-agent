// Modified from OpenAI Codex rust-v0.93.0 (Apache-2.0).

//! The interface's entry: the session it opens on the started Agent (one
//! reopened, or none until the first message creates it), the transcript's
//! mode for the run ([`TranscriptMode`]), and the terminal set up and
//! restored around the app loop.

use std::io::IsTerminal;
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;

use hanafubuki_agent::{
    AgentBackgroundEventSink, AgentHandle, AgentResumeCwd, AgentRuntime, AgentSessionId,
    AgentSessionListRequest, AgentStatusEventSink,
};

use crate::agent_bridge::{with_model, AgentBridge, AgentReply, BackgroundSink, StatusSink};
use crate::app::App;
use crate::app_event::{AppEvent, AppEventSender};
use crate::appearance::{Appearance, AppearanceEvent};
use crate::chatwidget::{ChatWidget, ChatWidgetInit};
use crate::cwd_prompt::{CwdChoice, CwdPrompt};
use crate::history_cell::HistoryRenderMode;
use crate::render::highlight::configure_theme;
use crate::transcript_mode::TranscriptMode;
use crate::tui::{self, FrameRequester, InputReader, RestoreOnDrop, Tui};
use crate::tui_state::TuiState;
use crate::update_notice::{TuiUpdateNotice, TuiUpdateNotifier};
use crate::user_message::UserMessage;

/// The channel the interface is told on, made before the Agent is: the
/// Agent's runtime takes its status sink ([`TuiEvents::status_sink`]).
pub struct TuiEvents {
    sender: AppEventSender,
    receiver: Receiver<AppEvent>,
    approvals: Arc<crate::agent_bridge::approvals::PeerApprovals>,
    questions: Arc<crate::agent_bridge::approvals::PeerQuestions>,
}

/// The protocol client and the terminal session identities used by its interaction handlers.
pub struct TuiClient {
    remote: Arc<crate::agent_bridge::backend::Remote>,
}
impl TuiClient {
    pub fn service(&self) -> Arc<hanafubuki_agent_app_server_client::RemoteAgentService> {
        self.remote.client()
    }
    pub fn into_backend(
        self,
        events: &TuiEvents,
        runtime: &tokio::runtime::Handle,
    ) -> Result<Arc<dyn crate::TuiBackend>, String> {
        self.remote.start_events(events.sender(), runtime)?;
        Ok(self.remote)
    }
}

impl TuiEvents {
    /// The loop's sender, for a host that produces events of its own.
    pub(crate) fn sender(&self) -> AppEventSender {
        self.sender.clone()
    }

    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        let (sender, receiver) = channel();
        Self {
            sender: AppEventSender::new(sender),
            receiver,
            approvals: Default::default(),
            questions: Default::default(),
        }
    }

    /// For `AgentRuntimeHost::status`: the interface notices when the
    /// Agent stops under a running turn.
    pub fn status_sink(&self) -> Arc<dyn AgentStatusEventSink> {
        Arc::new(StatusSink(self.sender.clone()))
    }

    /// For `AgentRuntimeHost::background`: the session shown is woken for
    /// its background work by the interface.
    pub fn background_sink(&self) -> Arc<dyn AgentBackgroundEventSink> {
        Arc::new(BackgroundSink(self.sender.clone()))
    }

    /// Builds a client whose approval and question requests reach this terminal.
    pub fn client(&self, config: hanafubuki_agent_app_server_client::RemoteConfig) -> TuiClient {
        TuiClient {
            remote: crate::agent_bridge::backend::Remote::interactive(
                config,
                self.approvals.clone(),
                self.questions.clone(),
                self.sender(),
            ),
        }
    }

    /// For the command line's update check, which may end before the
    /// interface runs, while it runs, or after it ends.
    pub fn update_notifier(&self) -> TuiUpdateNotifier {
        TuiUpdateNotifier::new(self.sender.clone())
    }
}

/// How the interface starts.
///
/// Not `Debug`: a backend is a live connection, and printing one says
/// nothing a reader could use.
#[derive(Clone, Default)]
pub struct TuiOptions {
    /// Submitted as the first message.
    pub prompt: Option<String>,
    /// The model of the sessions the interface creates, and of the one it
    /// resumes at the start, in place of the model policy's (`-m`).
    pub model: Option<String>,
    /// The role of the sessions the interface creates (`--role`).
    pub role: Option<String>,
    /// The working directory, as the header shows it.
    pub directory: String,
    /// A session to reopen in place of a new one.
    pub resume: Option<TuiResume>,
    /// Keeps the transcript in the terminal's scrollback, whatever
    /// `[tui]` prefers (`--no-alt-screen`).
    pub no_alt_screen: bool,
    /// A newer release an earlier check found, shown from the first frame.
    pub update_notice: Option<TuiUpdateNotice>,
    pub maintenance: Option<crate::TuiMaintenance>,
    /// Where the interface's calls go. `None` drives this machine's Agent
    /// through the facade; a host that reaches it another way — over the
    /// app-server protocol in its own process, or a peer's — hands its own
    /// here and the interface asks it everything it would have asked the
    /// facade.
    pub backend: Option<Arc<dyn crate::TuiBackend>>,
}

/// Which session `hanafubuki-agent resume` reopens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TuiResume {
    /// The one picked from the sessions (none until one is).
    Picker,
    /// The latest session a turn ran in; none when there is none.
    Last,
    Session(AgentSessionId),
}

/// Runs the interface on the started Agent until the person quits. Standard
/// input and output must be the terminal; the process's panic hook must be
/// installed already (the interface's own restores the terminal before it).
/// The terminal is restored on return. Returns the main session to resume, or
/// `None` if the interface exits without an open session.
pub fn run(
    events: TuiEvents,
    runtime: &Arc<AgentRuntime>,
    agent: &AgentHandle,
    options: TuiOptions,
) -> Result<Option<AgentSessionId>, String> {
    // A host that reaches the Agent another way — over the app-server
    // protocol in its own process, or a peer's — hands the backend in; the
    // interface never builds one, so it needs no crate that could.
    let mut bridge = match options.backend.clone() {
        Some(backend) => AgentBridge::with_backend(
            runtime.clone(),
            agent.clone(),
            options.model.clone(),
            options.role.clone(),
            events.sender.clone(),
            backend,
        ),
        None => AgentBridge::new(
            runtime.clone(),
            agent.clone(),
            options.model.clone(),
            options.role.clone(),
            events.sender.clone(),
        ),
    };
    bridge.bind_requests(events.approvals.clone(), events.questions.clone());
    let model_override = options.model.is_some();
    let mut resumed = None;
    let opened = match resumed_session(agent, options.resume, options.model)? {
        Some(session_id) => {
            // The session's tools work where it worked, as Codex's resume
            // moves there before it opens the conversation; an unset
            // setting asks once the terminal is up (`ask_resume_cwd`).
            let move_to = bridge.resume_cwd() == Some(AgentResumeCwd::Session);
            bridge.enter_session_workspace(session_id, move_to)?;
            resumed = Some(session_id);
            bridge.open(session_id)?
        }
        None => bridge.no_session()?,
    };
    let preferences = bridge.tui_preferences();
    crate::markdown_render::preferences::set(preferences.rendering);
    crate::markdown_render::preferences::set_web_link_display(
        crate::markdown_render::WebLinkDisplay::for_terminal(
            &crate::terminal_detection::terminal_info(),
            std::io::stdout().is_terminal(),
            std::env::var_os("STY").is_some(),
        ),
    );
    let theme_warning = configure_theme(
        preferences.theme.as_deref(),
        Some(runtime.storage_paths().root.join("themes")),
    );
    let (appearance, mut warnings) = Appearance::new(&preferences, options.directory.clone());
    warnings.extend(theme_warning);
    let render_mode = if preferences.raw_output {
        HistoryRenderMode::Raw
    } else {
        HistoryRenderMode::Rich
    };
    let terminal = tui::init().map_err(|error| format!("the terminal: {error}"))?;
    let restore = RestoreOnDrop;
    // Asked while raw mode is on and before the input thread reads the
    // terminal: in canonical mode the reply waits for a newline, and once
    // the thread reads, the reply would be taken for keys.
    let mode = TranscriptMode::resolve(&preferences, options.no_alt_screen, || {
        crate::terminal_detection::probe_apple_terminal_over_ssh().unwrap_or(false)
    });
    let enhanced_keys_supported = tui::enhanced_keys_supported();
    let mut tui = Tui::new(terminal);
    tui.set_input(
        InputReader::start(events.sender.clone())
            .map_err(|error| format!("the terminal's input: {error}"))?,
    );
    let chat_widget = ChatWidget::new(ChatWidgetInit {
        app_event_tx: events.sender.clone(),
        frame_requester: FrameRequester::new(events.sender.clone()),
        enhanced_keys_supported,
        directory: options.directory,
        owned_transcript: mode.is_owned(),
        fullscreen_preference: preferences.fullscreen_transcript,
        model_override,
        appearance,
    });
    let (tui_state, state_warning) =
        TuiState::load(&runtime.storage_paths().root, events.sender.clone());
    warnings.extend(state_warning);
    let mut app = App::new(
        chat_widget,
        bridge,
        events.sender.clone(),
        mode,
        render_mode,
        tui_state,
    );
    app.maintenance = options.maintenance;
    if mode.is_owned() {
        app.enter_owned_screen(&mut tui)
            .map_err(|error| format!("the terminal's alternate screen: {error}"))?;
    }
    if let Some(update) = app.bridge.reply(AgentReply::SessionOpened(opened)) {
        app.show_update(update);
    }
    warnings.extend(app.apply_preferences(preferences));
    if let Some(notice) = options.update_notice {
        app.apply_appearance(AppearanceEvent::UpdateNotice(notice));
    }
    let config_warnings = app.bridge.config_warnings();
    app.chat_widget
        .add_startup_warnings(warnings, config_warnings);
    if let Some(prompt) = options.prompt {
        app.chat_widget
            .submit_user_message(UserMessage::from_text(prompt));
    }
    if let Some(session_id) = resumed {
        ask_resume_cwd(&mut tui, &mut app, &events.receiver, session_id);
    }
    if options.resume == Some(TuiResume::Picker) {
        app.open_resume_picker(&mut tui, true);
    }
    let result = app.run(&mut tui, &events.receiver);
    app.save_state_on_exit();
    app.restore_terminal_title(&mut tui);
    tui.stop_input();
    if mode.is_owned() {
        let _ = tui.leave_alt_screen();
    }
    let left = tui.leave();
    drop(restore);
    result
        .and(left)
        .map(|()| app.main_session_id())
        .map_err(|error| format!("the terminal: {error}"))
}

/// The session to resume at the start, switched to the model asked for;
/// `None` for none.
fn resumed_session(
    agent: &AgentHandle,
    resume: Option<TuiResume>,
    model: Option<String>,
) -> Result<Option<AgentSessionId>, String> {
    let session_id = match resume {
        Some(TuiResume::Session(session_id)) => session_id,
        Some(TuiResume::Last) => match latest_session(agent)? {
            Some(session_id) => session_id,
            None => return Ok(None),
        },
        Some(TuiResume::Picker) | None => return Ok(None),
    };
    let session = agent
        .open_session(session_id, 1)
        .map_err(|error| format!("the session was not opened: {error}"))?
        .runtime;
    if let Some(model) = model {
        let call = agent.clone();
        agent
            .runtime()
            .block_on(async move { with_model(&call, session, model).await })
            .map_err(|failure| failure.to_string())??;
    }
    Ok(Some(session_id))
}

/// Asks which directory the resumed session works in, while `tui.resumeCwd`
/// is unset and the session worked elsewhere, and moves there when the
/// person picks the session's own; the prompt's Esc keeps the launch
/// directory.
fn ask_resume_cwd<B: ratatui::backend::Backend<Error = std::io::Error> + std::io::Write>(
    tui: &mut Tui<B>,
    app: &mut App,
    events: &Receiver<AppEvent>,
    session_id: AgentSessionId,
) {
    if app.bridge.resume_cwd().is_some() {
        return;
    }
    let Some(session_cwd) = app.bridge.session_workspace_elsewhere(session_id) else {
        return;
    };
    let Some(current_cwd) = app.bridge.workspace_cwd() else {
        return;
    };
    let mut prompt = CwdPrompt::new(current_cwd, session_cwd);
    loop {
        if tui
            .draw(u16::MAX, |frame| {
                prompt.render(frame.area(), frame.buffer_mut());
            })
            .is_err()
        {
            return;
        }
        let Ok(event) = events.recv() else {
            return;
        };
        if let AppEvent::Key(key) = event {
            match prompt.handle_key(key) {
                Some(Some(CwdChoice::Session)) => {
                    let _ = app.bridge.enter_session_workspace(session_id, true);
                    return;
                }
                Some(_) => return,
                None => {}
            }
        }
    }
}

/// The latest session a turn ran in.
fn latest_session(agent: &AgentHandle) -> Result<Option<AgentSessionId>, String> {
    Ok(
        find_session_page(agent, |session| session.latest_turn_phase.is_some())?
            .map(|session| session.session_id),
    )
}

/// The first session the pages of the list hold that `wanted` takes.
fn find_session_page(
    agent: &AgentHandle,
    wanted: impl Fn(&hanafubuki_agent::AgentSessionSummary) -> bool,
) -> Result<Option<hanafubuki_agent::AgentSessionSummary>, String> {
    let mut request = AgentSessionListRequest::default();
    loop {
        let page = agent
            .list_sessions_page(request.clone())
            .map_err(|error| format!("the sessions were not listed: {error}"))?;
        if let Some(session) = page.sessions.iter().find(|session| wanted(session)) {
            return Ok(Some(session.clone()));
        }
        match page.next_cursor {
            Some(cursor) => request.cursor = Some(cursor),
            None => return Ok(None),
        }
    }
}
