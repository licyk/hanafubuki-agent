// Modified from OpenAI Codex rust-v0.93.0 (Apache-2.0).

//! The interface's entry: the session it opens on the started Agent (one
//! reopened, or none until the first message creates it), the transcript's
//! mode for the run ([`TranscriptMode`]), and the terminal set up and
//! restored around the app loop.

use std::io::IsTerminal;
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;

use hanafubuki_agent_session_types::{AgentSessionId, AgentSessionListRequest};
use hanafubuki_agent_settings_types::AgentResumeCwd;
use ratatui::crossterm::event::{self, Event};

use crate::agent_bridge::{AgentBridge, AgentReply};
use crate::app::App;
use crate::app_event::{AppEvent, AppEventSender};
use crate::appearance::{Appearance, AppearanceEvent};
use crate::chatwidget::{ChatWidget, ChatWidgetInit};
use crate::cwd_prompt::{CwdChoice, CwdPrompt};
use crate::history_cell::HistoryRenderMode;

use crate::transcript_mode::TranscriptMode;
use crate::tui::{self, FrameRequester, InputReader, Tui};

use crate::update_notice::{TuiUpdateNotice, TuiUpdateNotifier};
use crate::user_message::UserMessage;

#[derive(Clone)]
pub(crate) struct RestartLocalDaemon {
    pub(crate) run: Arc<dyn Fn(u32, crate::DaemonRestart) -> Result<(), String> + Send + Sync>,
    pub(crate) allow_force: bool,
}

/// Events and interactive requests delivered to this terminal client.
pub struct TuiEvents {
    restart_local_daemon: Option<RestartLocalDaemon>,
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
    pub fn connect(
        self,
        events: &TuiEvents,
        io: &hanafubuki_agent_runtime::ContainedRuntime,
    ) -> Result<Arc<dyn crate::TuiBackend>, String> {
        hanafubuki_agent_foundation::startup_timings::mark("connect");
        let service = self.service();
        io.block_on(async move { service.connect().await })
            .map_err(|e| e.to_string())??;
        self.into_backend(events, io.handle())
    }

    pub fn into_backend(
        self,
        events: &TuiEvents,
        runtime: &tokio::runtime::Handle,
    ) -> Result<Arc<dyn crate::TuiBackend>, String> {
        self.remote.start_events(events.sender(), runtime)?;
        hanafubuki_agent_foundation::startup_timings::mark("subscribed");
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
            restart_local_daemon: None,
            sender: AppEventSender::new(sender),
            receiver,
            approvals: Default::default(),
            questions: Default::default(),
        }
    }

    /// Installs the CLI's restart operation for the confirmed local daemon PID.
    pub fn on_local_daemon_restart(
        &mut self,
        restart: impl Fn(u32) -> Result<(), String> + Send + Sync + 'static,
    ) {
        self.restart_local_daemon = Some(RestartLocalDaemon {
            run: Arc::new(move |pid, _| restart(pid)),
            allow_force: false,
        });
    }

    /// Installs a local restart operation that also supports confirmed interruptions.
    pub fn on_local_daemon_restart_with_mode(
        &mut self,
        restart: impl Fn(u32, crate::DaemonRestart) -> Result<(), String> + Send + Sync + 'static,
    ) {
        self.restart_local_daemon = Some(RestartLocalDaemon {
            run: Arc::new(restart),
            allow_force: true,
        });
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
    /// Mount only the core terminal plugin.
    pub safe_mode: bool,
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
    pub connection_profile: hanafubuki_agent_app_server_client::RemoteConfig,
    pub endpoint: Option<String>,
    pub local_daemon: Option<TuiLocalDaemon>,
    /// The CLI can reopen this terminal using its own installation. Its probe
    /// runs off the input loop, only when driving the private local daemon.
    pub local_cli_version: Option<TuiLocalCliVersion>,
    pub workspace_roots: Vec<std::path::PathBuf>,
    pub instructions_file: Option<String>,
    pub permission: Option<hanafubuki_agent_foundation::agent_settings::AgentPermissionMode>,
}

/// A lazy launcher for the private server, called only when a remote client selects local.
pub type TuiLocalDaemon =
    Arc<dyn Fn() -> Result<hanafubuki_agent_app_server_client::RemoteConfig, String> + Send + Sync>;

/// The version currently installed at the invoking CLI’s path.
pub type TuiLocalCliVersion = Arc<dyn Fn() -> Option<String> + Send + Sync>;

pub struct TuiExitSession {
    pub session_id: AgentSessionId,
    pub endpoint: Option<String>,
}

pub struct TuiExit {
    pub session: Option<TuiExitSession>,
    /// Explicitly requested after verifying a newer local CLI on disk.
    pub restart_tui: bool,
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
/// The terminal is restored before returning the exit action and main session.
pub fn run(
    events: TuiEvents,
    io: &hanafubuki_agent_runtime::ContainedRuntime,
    backend: Arc<dyn crate::TuiBackend>,
    options: TuiOptions,
) -> Result<TuiExit, String> {
    run_with_plugins(events, io, backend, options, Vec::new())
}

pub fn run_with_plugins(
    events: TuiEvents,
    io: &hanafubuki_agent_runtime::ContainedRuntime,
    backend: Arc<dyn crate::TuiBackend>,
    options: TuiOptions,
    plugins: Vec<hanafubuki_agent_ui_host::PluginDef>,
) -> Result<TuiExit, String> {
    let host = Arc::new(
        io.block_on(hanafubuki_agent_ui_host::UiHost::start(
            crate::commands::directory::builtin_plugin(),
            plugins,
            options.safe_mode,
        ))
        .map_err(|e| e.to_string())??,
    );
    let mut changes = host.subscribe();
    let _installed = crate::commands::directory::install(host.clone());
    let sender = events.sender();
    let watch = io.handle().spawn(async move {
        while changes.changed().await.is_ok() {
            sender.send(AppEvent::UiCommandsChanged);
        }
    });
    let result = run_terminal(events, io, backend, options);
    watch.abort();
    io.block_on(async move {
        host.shutdown(std::time::Instant::now() + hanafubuki_agent_host::PLUGIN_STOP_BOUND)
            .await
    })
    .map_err(|e| e.to_string())??;
    result
}

fn run_terminal(
    events: TuiEvents,
    io: &hanafubuki_agent_runtime::ContainedRuntime,
    backend: Arc<dyn crate::TuiBackend>,
    options: TuiOptions,
) -> Result<TuiExit, String> {
    let mut bridge = AgentBridge::with_backend(
        io.clone(),
        options.model.clone(),
        options.role.clone(),
        events.sender.clone(),
        backend,
    );
    bridge.configure_connection(
        options.connection_profile,
        options.endpoint,
        options.local_daemon,
        options.workspace_roots,
    );
    bridge.restart_local_daemon = events.restart_local_daemon.clone();
    bridge.launch_instructions = options.instructions_file;
    bridge.set_launch_permission(options.permission);
    bridge.bind_requests(events.approvals.clone(), events.questions.clone());
    let model_override = options.model.is_some();
    bridge.refresh_extensions();
    let mut resumed = None;
    let opened = match resumed_session(&bridge, options.resume)? {
        Some(session_id) => {
            // The session's tools work where it worked, as Codex's resume
            // moves there before it opens the conversation; an unset
            // setting asks once the terminal is up (`ask_resume_cwd`).
            let opened = bridge.open_at_start(session_id, options.model)?;
            let move_to = bridge.resume_cwd() == Some(AgentResumeCwd::Session);
            bridge.enter_session_workspace(session_id, move_to)?;
            resumed = Some(session_id);
            opened
        }
        None => bridge.no_session()?,
    };
    let directory = if options.directory.is_empty() {
        bridge.workspace_cwd().unwrap_or_default()
    } else {
        options.directory
    };
    hanafubuki_agent_foundation::startup_timings::mark("preferences");
    let preferences = bridge.tui_preferences();
    crate::markdown_render::preferences::set(preferences.rendering);
    crate::markdown_render::preferences::set_web_link_display(
        crate::markdown_render::WebLinkDisplay::for_terminal(
            &crate::terminal_detection::terminal_info(),
            std::io::stdout().is_terminal(),
            std::env::var_os("STY").is_some(),
        ),
    );
    let theme_warning = bridge.configure_themes(preferences.theme.as_deref());
    let (appearance, mut warnings) = Appearance::new(&preferences, directory.clone());
    warnings.extend(theme_warning);
    let render_mode = if preferences.raw_output {
        HistoryRenderMode::Raw
    } else {
        HistoryRenderMode::Rich
    };
    hanafubuki_agent_foundation::startup_timings::mark("terminal");
    let restore = tui::init().map_err(|error| format!("the terminal: {error}"))?;
    // Asked while raw mode is on and before the input thread reads the
    // terminal: in canonical mode the reply waits for a newline, and once
    // the thread reads, the reply would be taken for keys.
    let mode = TranscriptMode::resolve(&preferences, options.no_alt_screen, || {
        crate::terminal_detection::probe_apple_terminal_over_ssh().unwrap_or(false)
    });
    let terminal =
        tui::terminal(mode.is_owned()).map_err(|error| format!("the terminal: {error}"))?;
    let mut tui = Tui::new(terminal);
    let chat_widget = ChatWidget::new(ChatWidgetInit {
        app_event_tx: events.sender.clone(),
        frame_requester: FrameRequester::new(events.sender.clone()),
        enhanced_keys_supported: false,
        directory,
        owned_transcript: mode.is_owned(),
        fullscreen_preference: preferences.fullscreen_transcript,
        model_override,
        appearance,
    });
    hanafubuki_agent_foundation::startup_timings::mark("interface_state");
    let (tui_state, state_warning) = bridge.interface_state();
    warnings.extend(state_warning);
    let mut app = App::new(
        chat_widget,
        bridge,
        events.sender.clone(),
        mode,
        render_mode,
        tui_state,
    );
    app.maintenance.local_cli_version = options.local_cli_version;
    if mode.is_owned() {
        app.enter_owned_screen(&mut tui)
            .map_err(|error| format!("the terminal's alternate screen: {error}"))?;
    }
    warnings.extend(app.apply_preferences(preferences));
    if let Some(update) = app.bridge.reply(AgentReply::SessionOpened(opened)) {
        app.show_update(update);
    }
    if let Some(notice) = options.update_notice {
        app.apply_appearance(AppearanceEvent::UpdateNotice(Some(notice)));
    }
    let config_warnings = app.bridge.config_warnings();
    app.chat_widget
        .add_startup_warnings(warnings, config_warnings);
    if let Some(session_id) = resumed {
        ask_resume_cwd(&mut tui, &mut app, session_id);
    }
    tui.set_input(
        InputReader::start(events.sender.clone())
            .map_err(|error| format!("the terminal's input: {error}"))?,
    );
    hanafubuki_agent_foundation::startup_timings::mark("editor_ready");
    hanafubuki_agent_foundation::startup_timings::mark("submit_ready");
    if let Some(prompt) = options.prompt {
        app.chat_widget
            .submit_user_message(UserMessage::from_text(prompt));
    }
    if options.resume == Some(TuiResume::Picker) {
        app.open_resume_picker(&mut tui, true);
    }
    app.show_server_version();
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
        .map_err(|error| format!("the terminal: {error}"))?;
    let session = app
        .main_session_id()
        .map(|id| app.bridge.exit_session(id))
        .transpose()?;
    Ok(TuiExit {
        session,
        restart_tui: app.maintenance.restart_tui,
    })
}

fn resumed_session(
    bridge: &AgentBridge,
    resume: Option<TuiResume>,
) -> Result<Option<AgentSessionId>, String> {
    match resume {
        Some(TuiResume::Session(id)) => Ok(Some(bridge.display_session_id(id.value()))),
        Some(TuiResume::Last) => {
            let mut request = AgentSessionListRequest {
                with_turns: true,
                ..Default::default()
            };
            loop {
                let page = bridge.list_sessions(request.clone())?;
                if let Some(session) = page.sessions.iter().find(|s| s.latest_turn_phase.is_some())
                {
                    return Ok(Some(session.session_id));
                }
                let Some(cursor) = page.next_cursor else {
                    return Ok(None);
                };
                request.cursor = Some(cursor);
            }
        }
        Some(TuiResume::Picker) | None => Ok(None),
    }
}

/// Asks which directory the resumed session works in, while `tui.resumeCwd`
/// is unset and the session worked elsewhere, and moves there when the
/// person picks the session's own; the prompt's Esc keeps the launch
/// directory.
/// Read the terminal before starting the input thread. The app queue
/// already holds the replayed history and may contain server requests.
fn ask_resume_cwd<B: ratatui::backend::Backend<Error = std::io::Error> + std::io::Write>(
    tui: &mut Tui<B>,
    app: &mut App,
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
        let Ok(event) = event::read() else {
            return;
        };
        if let Event::Key(key) = event {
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
