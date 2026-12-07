//! Serving the Agent to the interface over the app-server protocol in this
//! same process: `app-server` runs here and the frames travel on channels
//! rather than a socket.
//!
//! It is how `--in-process` asks the interface to drive this machine's Agent
//! the way it drives a peer's, so a capability the protocol does not carry
//! shows up in a local run rather than on another machine. The connection
//! code lives here rather than in `hanafubuki-agent-tui` because that crate
//! is a library a host embeds, and it must not depend on the server.

use std::sync::Arc;

use hanafubuki_agent::CarrierMessage as Message;
use hanafubuki_agent::{
    AgentApplicationService, AgentCancellationToken, RemoteAgentService, RemoteConfig,
};
use hanafubuki_agent_app_server::{AppServer, AppServerOptions};
use hanafubuki_agent_app_server_protocol::frame::{Frame, LineDecoder};

/// Runs `app-server` for this process and answers with a backend over one
/// connection to it.
///
/// The server's carrier takes frames and the client writes JSON-RPC lines;
/// two pumps translate between the representations, so neither side learns
/// about the other. The connection's events reach `events`' loop the way a
/// peer's do.
pub(crate) async fn backend(
    service: Arc<AgentApplicationService>,
) -> Result<Arc<RemoteAgentService>, String> {
    let (to_server, mut server_inbound) = tokio::sync::mpsc::unbounded_channel::<Message>();
    let (from_server, client_reads) = tokio::sync::mpsc::unbounded_channel::<Message>();
    // The server's own channels: what it reads, and what it writes.
    let (frames_to_server, carrier_inbound) = tokio::sync::mpsc::unbounded_channel::<Frame>();
    let (carrier_outbound, mut frames_from_server) =
        tokio::sync::mpsc::unbounded_channel::<Frame>();

    // What the client writes, the server reads: one frame a line, which is
    // what the server's own carriers decode it with.
    tokio::spawn(async move {
        let mut decoder = LineDecoder::new();
        while let Some(message) = server_inbound.recv().await {
            let Message::Text(text) = message else {
                continue;
            };
            let (completed, _skipped) = decoder.push(text.as_str().as_bytes());
            for frame in completed {
                if frames_to_server.send(frame).is_err() {
                    return;
                }
            }
        }
    });

    // What the server writes, the client reads. The newline stays: it is
    // what the client's decoder splits on.
    tokio::spawn(async move {
        while let Some(frame) = frames_from_server.recv().await {
            let Ok(line) = frame.to_line() else {
                continue;
            };
            if from_server.send(Message::Text(line.into())).is_err() {
                return;
            }
        }
    });

    let options = AppServerOptions {
        server: hanafubuki_agent_app_server_protocol::ServerInfo {
            name: "hanafubuki-agent".to_string(),
            version: env!("CARGO_PKG_VERSION").to_string(),
        },
    };
    tokio::spawn(async move {
        let mut server = AppServer::new(service, options);
        let carrier = hanafubuki_agent_app_server::transport::Carrier {
            inbound: carrier_inbound,
            outbound: carrier_outbound,
            running: Box::pin(std::future::pending()),
        };
        // Its stop is the connection's end, which the client reports.
        let _ = server.serve(carrier).await;
    });

    let client = Arc::new(RemoteAgentService::rejecting(
        RemoteConfig::default(),
        AgentCancellationToken::default(),
    ));
    client
        .connect_over(client_reads, to_server, "in-process")
        .await
        .map_err(|error| format!("the in-process Agent was not reached: {error}"))?;
    Ok(client)
}
