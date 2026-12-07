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
    let token = match (&args.token_env, args.allow_anonymous) {
        (Some(name), _) => Some(std::env::var(name).map_err(|_| {
            format!("`{name}` is not set; the server would have no token to check")
        })?),
        (None, true) => None,
        (None, false) => {
            return Err(
                "the server refuses every connection without a token: name one with \
                 `--token-env`, or say `--allow-anonymous` to serve anyone who reaches the port"
                    .to_string(),
            )
        }
    };
    let listening_options = WebSocketOptions {
        address: ([127, 0, 0, 1], args.port).into(),
        token,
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
