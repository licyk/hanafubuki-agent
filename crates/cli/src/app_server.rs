//! `app-server`: serves this Agent to another application.
//!
//! Over stdio, standard output carries frames and nothing else, so a client
//! reading it never meets a diagnostic; every note goes to standard error, as
//! `exec --json` keeps its own stream clean. Over a WebSocket the same frames
//! travel as text, and the carrier owns only what is about the carrier: the
//! token, how many connections stand at once, and a ping that tells a dead
//! peer from a quiet one.

use std::sync::Arc;

use hanafubuki_agent::AgentApplicationService;
use hanafubuki_agent_app_server::transport::websocket::{listen, WebSocketOptions};
use hanafubuki_agent_app_server::transport::Carrier;
use hanafubuki_agent_app_server::{AppServer, AppServerOptions};
use hanafubuki_agent_app_server_protocol::payload::ServerInfo;

use crate::agent::{block_on, Standalone};
use crate::cli::{AppServerArgs, AppServerTransport, GlobalArgs};
use crate::exit::Failure;
use hanafubuki_agent_app_server::{Routes, ServerBackground, ServerMaintenance};

pub(crate) fn run(global: &GlobalArgs, args: AppServerArgs) -> Result<(), Failure> {
    // This entry point still runs on the single main thread. Keep both
    // launch markers out of the environment inherited by tools.
    let ready_pipe = std::env::var_os(crate::daemon::READY_PIPE).is_some();
    let terminal_launch = std::env::var_os("HANAFUBUKI_TUI_LAUNCHED_DAEMON").is_some();
    std::env::remove_var(crate::daemon::READY_PIPE);
    std::env::remove_var("HANAFUBUKI_TUI_LAUNCHED_DAEMON");
    let boot = if ready_pipe && matches!(args.transport, AppServerTransport::Socket) {
        if let Some(path) = &args.socket_path {
            let Some(lock) = claim_boot(path).map_err(|e| Failure::new(e.to_string()))? else {
                return Ok(());
            };
            Some(lock)
        } else {
            None
        }
    } else {
        None
    };
    let (background, worker) = ServerBackground::channel();
    let host = hanafubuki_agent::AgentRuntimeHost {
        background,
        ..Default::default()
    };
    let standalone = Standalone::open(global, host)?;
    let instance = standalone.dirs.instance_id().map_err(Failure::new)?;
    let mut startup = crate::daemon::startup_options(global).map_err(Failure::new)?;
    if terminal_launch {
        startup.insert("terminalLaunch".into(), "1".into());
    }

    let maintenance = crate::maintenance::handler(&standalone, global.safe_mode);
    let thread_node = global.thread_node.clone();
    let result = standalone.start().and_then(|agent| {
        block_on(&agent, |agent| async move {
            let service = agent.service();
            let threads = hanafubuki_agent_app_server::ThreadServer::start(
                (*service).clone(),
                thread_node.as_deref(),
            )
            .await?;
            let routes = Arc::new(Routes::new());
            let background = worker.run(service.clone(), routes.clone());
            let serving = async move {
                match args.transport {
                    AppServerTransport::Stdio => serve(
                        service,
                        routes,
                        instance,
                        maintenance,
                        hanafubuki_agent_app_server::transport::stdio::carrier(),
                    )
                    .await
                    .map(|_| None),
                    AppServerTransport::Websocket => {
                        websocket(service, routes, instance, args, maintenance)
                            .await
                            .map(|_| None)
                    }
                    AppServerTransport::Socket => socket(
                        service,
                        routes,
                        instance,
                        args,
                        startup,
                        maintenance,
                        Ready {
                            pipe: ready_pipe,
                            boot,
                        },
                    )
                    .await
                    .map(Some),
                }
            };
            let result = tokio::select! {
                result = serving => result,
                () = background => Err("the server background event stream closed".to_string()),
            };
            if let Some(threads) = threads {
                threads.shutdown().await;
            }
            result
        })
    });
    standalone.shutdown();
    result.map(drop)
}

struct Ready {
    pipe: bool,
    boot: Option<std::fs::File>,
}

/// The child owns recovery even if its launcher disappears. If two detached
/// children reach this point together, the second waits for the first to
/// listen and exits. Its launcher then probes the existing socket.
fn claim_boot(path: &std::path::Path) -> std::io::Result<Option<std::fs::File>> {
    let boot = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(path.with_extension("boot.lock"))?;
    match boot.try_lock() {
        Ok(()) => Ok(Some(boot)),
        Err(std::fs::TryLockError::WouldBlock) => {
            boot.lock()?;
            Ok(None)
        }
        Err(std::fs::TryLockError::Error(error)) => Err(error),
    }
}

/// One connection over stdio, until the client closes it.
async fn serve(
    service: Arc<AgentApplicationService>,
    routes: Arc<Routes>,
    instance: String,
    maintenance: ServerMaintenance,
    carrier: Carrier,
) -> Result<(), String> {
    let mut server = AppServer::over(service, options(), routes, 1)
        .with_maintenance(maintenance)
        .with_instance_id(instance);
    server.serve(carrier).await
}

/// A WebSocket server on loopback, serving every connection it accepts until
/// the process is stopped.
async fn websocket(
    service: Arc<AgentApplicationService>,
    routes: Arc<Routes>,
    instance: String,
    args: AppServerArgs,
    maintenance: ServerMaintenance,
) -> Result<(), String> {
    let policy = credential(&args)?;
    // A listener others can reach and no policy guards is refused rather
    // than started: the caller has to mean it.
    if hanafubuki_agent_websocket_auth::is_unauthenticated_non_loopback_listener(args.bind, &policy)
    {
        return Err(format!(
            "refusing to start non-loopback websocket listener {} without authentication: \
             configure `--ws-auth capability-token` or `--ws-auth signed-bearer-token`",
            args.bind
        ));
    }
    let listening_options = WebSocketOptions {
        address: args.bind,
        auth: policy,
        max_connections: args.max_connections,
    };
    let connections = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let stopping = hanafubuki_agent_app_server::ShutdownSignal::new();
    let shutdown = stopping.clone();
    let draining = service.clone();
    let listing = listen(listening_options, move |carrier| {
        let service = service.clone();
        let shutdown = shutdown.clone();
        // The routes belong to the process, not to a connection: a turn
        // outlives the connection that started it, so a client that reconnects
        // and takes a session over is where the rest of that turn goes.
        let routes = routes.clone();
        let instance = instance.clone();
        let maintenance = maintenance.clone();
        let connection = connections.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        async move {
            let mut server =
                AppServer::over_process(service, options(), routes, connection, Some(shutdown))
                    .with_maintenance(maintenance)
                    .with_instance_id(instance);
            server.serve(carrier).await
        }
    })
    .await?;
    eprintln!("app-server listening on ws://{}", listing.address);
    drain(&stopping, &draining).await;
    listing.stop();
    Ok(())
}

/// A Unix domain socket on this machine, serving every connection it accepts
/// until the process is stopped. Its directory is this user's alone, which is
/// what stands in for a credential: nothing else can reach the path.
async fn socket(
    service: Arc<AgentApplicationService>,
    routes: Arc<Routes>,
    instance: String,
    args: AppServerArgs,
    startup: std::collections::BTreeMap<String, String>,
    maintenance: ServerMaintenance,
    ready: Ready,
) -> Result<hanafubuki_agent_app_server::transport::socket::Listening, String> {
    // What the idle check reads: the Agent (for a turn still running) and how
    // many connections stand.
    let idle_agent = service.clone();
    let path = match args.socket_path {
        Some(path) => path,
        None => {
            #[cfg(unix)]
            hanafubuki_agent_local_socket::prepare_shared_daemon_socket_directory()
                .map_err(|e| e.to_string())?;
            hanafubuki_agent_app_server::transport::socket::instance_socket_path(&instance)?
        }
    };
    let connections = Arc::new(std::sync::atomic::AtomicU64::new(0));
    // A host that asks the daemon to stop ends the process, not only its own
    // connection: the next connection would otherwise be served as if
    // nothing had happened.
    let shutdown = hanafubuki_agent_app_server::ShutdownSignal::local_daemon();
    let stopping = shutdown.clone();
    let listening = hanafubuki_agent_app_server::transport::socket::listen(path, move |carrier| {
        let service = service.clone();
        // The routes belong to the process: a turn outlives the connection
        // that started it, so a host that reconnects and takes a session over
        // is where the rest of that turn goes.
        let routes = routes.clone();
        let instance = instance.clone();
        let maintenance = maintenance.clone();
        let shutdown = shutdown.clone();
        let startup = startup.clone();
        let connection = connections.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        async move {
            let mut server =
                AppServer::over_process(service, options(), routes, connection, Some(shutdown))
                    .with_maintenance(maintenance)
                    .with_instance_id(instance)
                    .with_startup_options(startup);
            server.serve(carrier).await
        }
    })
    .await?;
    eprintln!("app-server listening on {}", listening.path.display());
    let bound = listening.path.clone();
    let settings = idle_settings(&idle_agent).await?;
    hanafubuki_agent::startup_timings::mark("listening");
    drop(ready.boot);
    if ready.pipe {
        // The launching terminal can close before the daemon is ready.
        use std::io::Write;
        let mut pipe = std::io::stdout().lock();
        let _ = pipe.write_all(&[1]).and_then(|()| pipe.flush());
    }
    let idle_connections = listening.standing.clone();
    // A `shutdown` over the socket asks the process to end, but a turn that is
    // running is work somebody asked for: it finishes before the daemon does.
    // Signalling the process instead would kill it mid-step, which is exactly
    // what the daemon exists to prevent.
    let draining_agent = idle_agent.clone();
    let idle = idle_exit(settings, idle_agent.clone(), idle_connections);
    // The idle clock runs beside the stop request: whichever happens first
    // ends the process, and the clock is pinned so `select!` polls it rather
    // than consuming it.
    let mut idle = idle.map(Box::pin);
    tokio::select! {
        _ = drain(&stopping, &draining_agent) => {}
        _ = async {
            match idle.as_mut() {
                Some(idle) => idle.await,
                // No clock was configured: this arm never fires, which is
                // what leaves only the stop request.
                None => std::future::pending().await,
            }
        } => log_idle_exit(),
    }
    // The rendezvous path is a socket, not a record: a daemon that is gone
    // leaves nothing behind for the next one to trip over.
    let _ = std::fs::remove_file(&bound);
    listening.stop_accepting();
    Ok(listening)
}

async fn drain(
    signal: &hanafubuki_agent_app_server::ShutdownSignal,
    agent: &AgentApplicationService,
) {
    signal.wait().await;
    while !signal.is_forced() && (signal.admitting_work() || agent.has_active_work()) {
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
}

/// The `[appServer]` settings, as the Agent's configuration resolved them.
async fn idle_settings(
    agent: &Arc<AgentApplicationService>,
) -> Result<hanafubuki_agent::AgentAppServerSettings, String> {
    let view = agent.settings_view().await?;
    Ok(view.settings.app_server)
}

/// When a daemon that nothing is asking anything should end itself, when the
/// configuration asks for that at all.
///
/// The condition is checked afresh on every tick: a turn that started while
/// the clock ran — or a connection that arrived — resets it, so the daemon
/// never ends while something is happening. A turn already running is the one
/// thing that always holds it up, which is what keeps the "a turn outlives
/// its client" property from being undone by a timer.
fn idle_exit(
    settings: hanafubuki_agent::AgentAppServerSettings,
    agent: Arc<AgentApplicationService>,
    connections: hanafubuki_agent_app_server::transport::socket::Standing,
) -> Option<impl std::future::Future<Output = ()>> {
    let idle_for = settings.idle_exit()?;
    let needs_no_connections = settings.idle_exit_when_no_connections;
    Some(async move {
        loop {
            tokio::time::sleep(idle_for).await;
            // Re-checked after the wait rather than before it: the point of
            // the timer is to fire when the machine went quiet, not to fire
            // an interval later regardless.
            if needs_no_connections && connections.load(std::sync::atomic::Ordering::Relaxed) > 0 {
                continue;
            }
            if agent.has_active_work() {
                continue;
            }
            return;
        }
    })
}

fn log_idle_exit() {
    log::info!("the app-server daemon exited: nothing was running and nothing was connected");
}

fn options() -> AppServerOptions {
    AppServerOptions {
        server: ServerInfo {
            name: "hanafubuki-agent".to_string(),
            version: env!("CARGO_PKG_VERSION").to_string(),
        },
    }
}

/// What a caller's credential is checked against, from the flags that named
/// it.
///
/// `--ws-auth` is the full form. `--token-env` and `--allow-anonymous` stay as
/// shorthands for the two cases a deployment writes most: a capability token
/// kept in the environment, and a listener that asks nothing.
fn credential(
    args: &AppServerArgs,
) -> Result<hanafubuki_agent_websocket_auth::WebsocketAuthPolicy, String> {
    let named = args.auth.ws_auth.is_some();
    if named && (args.token_env.is_some() || args.allow_anonymous) {
        return Err(
            "`--ws-auth` cannot be combined with `--token-env` or `--allow-anonymous`: \
             they name the same choice"
                .to_string(),
        );
    }
    if let Some(name) = &args.token_env {
        let token = std::env::var(name)
            .map_err(|_| format!("`{name}` is not set; the server would have no token to check"))?;
        return Ok(
            hanafubuki_agent_websocket_auth::WebsocketAuthPolicy::capability_token(token.trim()),
        );
    }
    if args.allow_anonymous {
        return Ok(hanafubuki_agent_websocket_auth::WebsocketAuthPolicy::none());
    }
    let settings = args
        .auth
        .clone()
        .try_into_settings()
        .map_err(|error| format!("`--ws-auth`: {error}"))?;
    if settings.config.is_none() {
        return Err(
            "the server refuses every connection without a credential: name one with \
             `--ws-auth capability-token` (or `--token-env`), or say `--allow-anonymous` \
             to serve anyone who reaches the address"
                .to_string(),
        );
    }
    hanafubuki_agent_websocket_auth::policy_from_settings(&settings)
        .map_err(|error| format!("the credential could not be read: {error}"))
}
