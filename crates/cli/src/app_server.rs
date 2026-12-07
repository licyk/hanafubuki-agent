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

use crate::agent::{block_on, with_agent};
use crate::cli::{AppServerArgs, AppServerTransport, GlobalArgs};
use crate::exit::Failure;

pub(crate) fn run(global: &GlobalArgs, args: AppServerArgs) -> Result<(), Failure> {
    with_agent(global, |agent| {
        block_on(agent, |agent| async move {
            let service = agent.service();
            match args.transport {
                AppServerTransport::Stdio => {
                    serve(
                        service,
                        hanafubuki_agent_app_server::transport::stdio::carrier(),
                    )
                    .await
                }
                AppServerTransport::Websocket => websocket(service, args).await,
            }
        })
    })
}

/// One connection over stdio, until the client closes it.
async fn serve(service: Arc<AgentApplicationService>, carrier: Carrier) -> Result<(), String> {
    let mut server = AppServer::new(service, options());
    server.serve(carrier).await
}

/// A WebSocket server on loopback, serving every connection it accepts until
/// the process is stopped.
async fn websocket(
    service: Arc<AgentApplicationService>,
    args: AppServerArgs,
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
    let routes = Arc::new(hanafubuki_agent_app_server::Routes::new());
    let connections = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let listing = listen(listening_options, move |carrier| {
        let service = service.clone();
        // The routes belong to the process, not to a connection: a turn
        // outlives the connection that started it, so a client that reconnects
        // and takes a session over is where the rest of that turn goes.
        let routes = routes.clone();
        let connection = connections.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        async move {
            let mut server = AppServer::over(service, options(), routes, connection);
            server.serve(carrier).await
        }
    })
    .await?;
    eprintln!("app-server listening on ws://{}", listing.address);
    // The listener runs until the process stops; a signal ends it there.
    std::future::pending::<()>().await;
    Ok(())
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
