//! `app-server`: serves this Agent over standard input and output, so
//! another application can drive it.
//!
//! Standard output carries frames and nothing else, so a client reading it
//! never meets a diagnostic; every note goes to standard error, as `exec
//! --json` keeps its own stream clean.

use std::sync::Arc;

use hanafubuki_agent_app_server_protocol::payload::ServerInfo;

use crate::agent::{block_on, with_agent};
use crate::cli::GlobalArgs;
use crate::exit::Failure;

pub(crate) fn run(global: &GlobalArgs) -> Result<(), Failure> {
    with_agent(global, |agent| {
        block_on(agent, |agent| async move {
            let service = agent.service();
            serve(service).await
        })
    })
}

/// Serves one connection until the client closes it.
async fn serve(service: Arc<hanafubuki_agent::AgentApplicationService>) -> Result<(), String> {
    let carrier = hanafubuki_agent_app_server::transport::stdio::carrier();
    let mut server = hanafubuki_agent_app_server::AppServer::new(
        service,
        hanafubuki_agent_app_server::AppServerOptions {
            server: ServerInfo {
                name: "hanafubuki-agent".to_string(),
                version: env!("CARGO_PKG_VERSION").to_string(),
            },
        },
    );
    server.serve(carrier).await
}
