//! Connection and session preparation run on the existing runtime. The main
//! thread owns the terminal and answers choices on the same queue as the app.
use super::screen::Screen;
use super::{RestartLocalDaemon, TuiEvents, TuiExit, TuiOptions, TuiResume};
use crate::agent_bridge::{approvals, backend::Remote, AgentBridge, Prepared};
use crate::app_event::{AppEvent, AppEventSender};
use crate::{DaemonRestart, TuiBackend};
use hanafubuki_agent_app_server_client::{RemoteAgentService, RemoteConfig};
use hanafubuki_agent_foundation::startup_timings;
use hanafubuki_agent_runtime::ContainedRuntime;
use hanafubuki_agent_settings_types::{AgentAlternateScreen, AgentResumeCwd};
use hanafubuki_agent_ui_host::{PluginDef, UiHost};
use std::future::Future;
use std::sync::Arc;
use tokio::sync::oneshot;

pub(crate) enum Change {
    Stage(&'static str),
    Preferences {
        screen: AgentAlternateScreen,
        keys: crate::keymap::Keymap,
        can_submit: bool,
        disable_paste_burst: bool,
        vim: bool,
    },
    Daemon(String, u32, u32, oneshot::Sender<Option<DaemonRestart>>),
    Directory(String, String, oneshot::Sender<AgentResumeCwd>),
    Focus(bool),
    Finished,
    HostFailed,
    Handoff,
}

/// The CLI resolves a target. The terminal owns interaction with the person.
#[derive(Clone)]
pub struct TuiStartup {
    pub(super) sender: AppEventSender,
    approvals: Arc<approvals::PeerApprovals>,
    questions: Arc<approvals::PeerQuestions>,
    restart: Option<RestartLocalDaemon>,
}

impl TuiStartup {
    pub(super) fn send(&self, change: Change) {
        self.sender.send(AppEvent::Startup(Box::new(change)));
    }

    /// Only a locally discovered daemon with an incompatible protocol needs
    /// a decision before the standard handshake can run.
    pub async fn daemon_choice(
        &self,
        server: String,
        protocol: u32,
        pid: u32,
    ) -> Result<Option<DaemonRestart>, String> {
        let (send, choice) = oneshot::channel();
        self.send(Change::Daemon(server, protocol, pid, send));
        let mode = choice.await.map_err(|_| "daemon selection cancelled")?;
        if mode.is_some() {
            self.send(Change::Stage("Restarting local daemon"));
        }
        Ok(mode)
    }

    async fn connect(&self, target: RemoteConfig) -> Result<Connected, String> {
        self.send(Change::Stage("Connecting to the server"));
        startup_timings::mark("connect");
        let remote = Remote::interactive(
            target,
            self.approvals.clone(),
            self.questions.clone(),
            self.sender.clone(),
        );
        let service = StopOnDrop(remote.client());
        service
            .0
            .connect()
            .await
            .map_err(|e| format!("connecting to the server: {e}"))?;
        remote.start_events(self.sender.clone(), &tokio::runtime::Handle::current())?;
        startup_timings::mark("subscribed");
        Ok(Connected {
            backend: remote,
            client: Some(service),
        })
    }

    async fn prepare(
        self,
        io: ContainedRuntime,
        options: TuiOptions,
        connected: Connected,
    ) -> Result<(Prepared, Option<StopOnDrop>), String> {
        self.send(Change::Stage(match options.resume {
            Some(TuiResume::Picker) => "Loading sessions",
            Some(_) => "Resuming session",
            None => "Preparing workspace",
        }));
        let mut bridge = AgentBridge::with_backend(
            io,
            options.model,
            options.role,
            self.sender.clone(),
            connected.backend,
        );
        bridge.configure_connection(
            options.connection_profile,
            options.endpoint,
            options.local_daemon,
            options.workspace_roots,
        );
        bridge.restart_local_daemon = self.restart.clone();
        bridge.launch_instructions = options.instructions_file;
        bridge.set_launch_permission(options.permission);
        bridge.bind_requests(self.approvals.clone(), self.questions.clone());
        let mut key_warnings = Vec::new();
        let mut prepared = bridge
            .prepare(options.resume, |prefs, known| {
                let screen =
                    crate::transcript_mode::TranscriptMode::requested(prefs, options.no_alt_screen);
                let (keymap, warnings) = crate::keymap::Keymap::resolve(&prefs.keymap);
                self.send(Change::Preferences {
                    screen,
                    keys: keymap,
                    can_submit: known && warnings.is_empty(),
                    disable_paste_burst: prefs.disable_paste_burst,
                    vim: prefs.vim_mode_default,
                });
                key_warnings = warnings;
            })
            .await
            .map_err(|e| match options.resume {
                Some(TuiResume::Session(_) | TuiResume::Last) => {
                    format!("resuming the session: {e}")
                }
                _ => format!("preparing the workspace: {e}"),
            })?;
        prepared.warnings.extend(key_warnings);
        if let Some(workspace) = prepared.resumed.take() {
            let choice = match (
                prepared.preferences.resume_cwd,
                workspace.choice(&prepared.launch),
            ) {
                (Some(mode), _) => mode,
                (None, Some((current, saved))) => {
                    let (send, choice) = oneshot::channel();
                    self.send(Change::Directory(current, saved, send));
                    choice.await.map_err(|_| "directory selection cancelled")?
                }
                (None, None) => AgentResumeCwd::Session,
            };
            let chosen = prepared
                .bridge
                .choose_workspace(workspace, prepared.launch.clone(), choice)
                .await?;
            prepared.opened.directory = chosen.first().map(|p| p.display().to_string());
        }
        Ok((prepared, connected.client))
    }
}

pub(super) struct Connected {
    backend: Arc<dyn TuiBackend>,
    client: Option<StopOnDrop>,
}

impl Connected {
    pub(super) fn existing(backend: Arc<dyn TuiBackend>) -> Self {
        Self {
            backend,
            client: None,
        }
    }
}

struct StopOnDrop(Arc<RemoteAgentService>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.stop();
    }
}

/// Start editing while the CLI discovers or launches the server. Returning
/// `Ok(None)` from `target` cancels the launch without creating a session.
pub fn run_connecting<F, Fut>(
    events: TuiEvents,
    io: &ContainedRuntime,
    options: TuiOptions,
    target: F,
) -> Result<TuiExit, String>
where
    F: FnOnce(TuiStartup) -> Fut + Send + 'static,
    Fut: Future<Output = Result<Option<RemoteConfig>, String>> + Send + 'static,
{
    run(events, io, options, Vec::new(), move |ui| async move {
        let Some(target) = target(ui.clone()).await? else {
            return Ok(None);
        };
        ui.connect(target).await.map(Some)
    })
}

// A contained panic also wakes the main loop, which joins the failed task.
struct Notify(TuiStartup, Change);
impl Drop for Notify {
    fn drop(&mut self) {
        self.0
            .send(std::mem::replace(&mut self.1, Change::Finished));
    }
}

pub(super) fn run<F, Fut>(
    mut events: TuiEvents,
    io: &ContainedRuntime,
    options: TuiOptions,
    plugins: Vec<PluginDef>,
    connect: F,
) -> Result<TuiExit, String>
where
    F: FnOnce(TuiStartup) -> Fut + Send + 'static,
    Fut: Future<Output = Result<Option<Connected>, String>> + Send + 'static,
{
    let ui = TuiStartup {
        sender: events.sender(),
        approvals: events.approvals.clone(),
        questions: events.questions.clone(),
        restart: events.restart_local_daemon.clone(),
    };
    let mut screen = Screen::new(&ui, &options)?;
    let mut host_done = Notify(ui.clone(), Change::HostFailed);
    let safe_mode = options.safe_mode;
    let host = io.handle().spawn(async move {
        let plugins = std::iter::once(crate::plugins::trajectory::plugin())
            .chain(plugins)
            .collect();
        let result = UiHost::start(
            crate::commands::directory::builtin_plugin(),
            plugins,
            safe_mode,
        )
        .await;
        if result.is_ok() {
            host_done.1 = Change::Finished;
        }
        drop(host_done);
        result
    });
    let done = Notify(ui.clone(), Change::Finished);
    let start = ui.clone();
    let runtime = io.clone();
    let launch = options.clone();
    let preparing = io.handle().spawn(async move {
        let _done = done;
        let Some(connected) = connect(start.clone()).await? else {
            return Ok(None);
        };
        start.prepare(runtime, launch, connected).await.map(Some)
    });
    let ready = screen.wait(&ui, &events.receiver);
    if !matches!(ready, Ok(true)) {
        preparing.abort();
        screen.close();
    }
    let host = Arc::new(io.handle().block_on(host).map_err(|e| e.to_string())??);
    let prepared = io.handle().block_on(preparing);
    let result = (|| {
        if !ready? {
            return Ok(TuiExit::cancelled());
        }
        let Some((prepared, _client)) = prepared.map_err(|e| e.to_string())?? else {
            return Ok(TuiExit::cancelled());
        };
        let mut changes = host.subscribe();
        let _installed = crate::commands::directory::install(host.clone());
        crate::commands::directory::trajectory_available(prepared.bridge.supports_trajectory());
        let sender = events.sender();
        let watch = io.handle().spawn(async move {
            while changes.changed().await.is_ok() {
                sender.send(AppEvent::UiCommandsChanged);
            }
        });
        let result = screen.run(&mut events, options, prepared);
        watch.abort();
        result
    })();
    drop(screen);
    io.block_on(async move {
        host.shutdown(std::time::Instant::now() + hanafubuki_agent_host::PLUGIN_STOP_BOUND)
            .await
    })
    .map_err(|e| e.to_string())??;
    result
}
