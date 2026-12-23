// Modified from OpenAI Codex rust-v0.93.0 (Apache-2.0).

//! The interface's entry: the session it opens on the started Agent (one
//! reopened, or none until the first message creates it), the transcript's
//! mode for the run ([`TranscriptMode`]), and the terminal set up and
//! restored around the app loop.

use std::io::IsTerminal;
use std::sync::mpsc::channel;
use std::sync::Arc;

use hanafubuki_agent_session_types::AgentSessionId;
mod line;
mod screen;
mod startup;
pub(crate) use startup::Change;
pub use startup::{run_connecting, TuiStartup};

use crate::agent_bridge::AgentReply;
use crate::app::App;
use crate::app_event::{AppEvent, AppEventSender};
use crate::appearance::{Appearance, AppearanceEvent};
use crate::chatwidget::{ChatWidget, ChatWidgetInit};
use crate::history_cell::HistoryRenderMode;

use crate::transcript_mode::TranscriptMode;
use crate::tui::{FrameRequester, Tui};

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
    /// The app loop's queues, from the first frame of the startup screen to
    /// the app's last; the screen and the app take the same one in turn.
    receive: crate::app::InputReceiver,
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

    /// The startup screen's receive side: the same two queues and the same
    /// priority order as the app loop's. The screen hands the same one to
    /// the app, so nothing queued during startup is left behind.
    pub(crate) fn input(&self) -> &crate::app::InputReceiver {
        &self.receive
    }

    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        let (sender, receiver) = channel();
        let (input_sender, input_receiver) = channel();
        let sender = AppEventSender::with_input(sender, Some(input_sender));
        Self {
            restart_local_daemon: None,
            receive: crate::app::InputReceiver::from_receivers(input_receiver, receiver)
                .with_input_wake(sender.input_wake()),
            sender,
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
    startup::run(events, io, options, plugins, move |_| async move {
        Ok(Some(startup::Connected::existing(backend)))
    })
}

impl TuiExit {
    fn cancelled() -> Self {
        Self {
            session: None,
            restart_tui: false,
        }
    }
}

fn run_app(
    events: &mut TuiEvents,
    options: TuiOptions,
    prepared: crate::agent_bridge::Prepared,
    mode: TranscriptMode,
    tui: &mut Tui,
    draft: crate::bottom_pane::StartupDraft,
    queued: Vec<AppEvent>,
) -> Result<TuiExit, String> {
    let model_override = options.model.is_some();
    let crate::agent_bridge::Prepared {
        bridge,
        preferences,
        launch,
        opened,
        tui_state,
        themes,
        mut warnings,
        ..
    } = prepared;
    let directory = launch
        .first()
        .map(|p| p.display().to_string())
        .unwrap_or(options.directory);
    crate::markdown_render::preferences::set(preferences.rendering);
    crate::markdown_render::preferences::set_web_link_display(
        crate::markdown_render::WebLinkDisplay::for_terminal(
            &crate::terminal_detection::terminal_info(),
            std::io::stdout().is_terminal(),
            std::env::var_os("STY").is_some(),
        ),
    );
    let theme_warning =
        crate::render::highlight::configure_theme(preferences.theme.as_deref(), themes);
    let (appearance, appearance_warnings) = Appearance::new(&preferences, directory.clone());
    warnings.extend(appearance_warnings);
    warnings.extend(theme_warning);
    let render_mode = if preferences.raw_output {
        HistoryRenderMode::Raw
    } else {
        HistoryRenderMode::Rich
    };
    let frame_requester = FrameRequester::new(events.sender.clone());
    let chat_widget = ChatWidget::new(ChatWidgetInit {
        app_event_tx: events.sender.clone(),
        frame_requester: frame_requester.clone(),
        enhanced_keys_supported: false,
        directory,
        owned_transcript: mode.is_owned(),
        fullscreen_preference: preferences.fullscreen_transcript,
        model_override,
        appearance,
    });
    let mut app = App::new(
        chat_widget,
        bridge,
        events.sender.clone(),
        mode,
        render_mode,
        tui_state,
    );
    app.maintenance.local_cli_version = options.local_cli_version;
    app.apply_mapped_preferences(preferences);
    if let Some(update) = app
        .bridge
        .reply(AgentReply::SessionOpened(Box::new(opened)))
    {
        app.show_update(update);
    }
    if let Some(notice) = options.update_notice {
        app.apply_appearance(AppearanceEvent::UpdateNotice(Some(notice)));
    }
    app.read_startup_details(warnings);
    for event in queued {
        if !app.handle_event(tui, event) {
            return Ok(TuiExit::cancelled());
        }
    }
    let ordinary = options.resume.is_none() && options.prompt.is_none();
    if options.resume == Some(TuiResume::Picker) {
        app.open_resume_picker(tui, true);
    }
    app.show_server_version();
    hanafubuki_agent_foundation::startup_timings::mark("submit_ready");
    if let Some(prompt) = options.prompt {
        app.chat_widget
            .submit_user_message(UserMessage::interactive(prompt));
    }
    app.chat_widget.take_startup_draft(draft, ordinary);
    let result = app.run(tui, events.input(), Some(&frame_requester));
    app.save_state_on_exit();
    app.restore_terminal_title(tui);
    result.map_err(|error| format!("the terminal: {error}"))?;
    let session = app
        .main_session_id()
        .map(|id| app.bridge.exit_session(id))
        .transpose()?;
    Ok(TuiExit {
        session,
        restart_tui: app.maintenance.restart_tui,
    })
}
