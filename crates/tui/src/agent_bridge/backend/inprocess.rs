//! This machine's Agent, reached over the app-server protocol the way a peer
//! is: `app-server` runs in this process and the frames travel on a pair of
//! channels instead of a socket.
//!
//! It exists so that a local session and a remote one take the same code. A
//! capability the protocol does not carry is missing here too, which a test
//! notices at once rather than a person noticing on another machine.

use std::sync::Arc;

use hanafubuki_agent::{
    AgentApplicationService, AgentCancellationToken, RemoteAgentService, RemoteConfig,
};
use hanafubuki_agent_app_server::{AppServer, AppServerOptions};
use hanafubuki_agent_plugin_remote::CarrierMessage as Message;

use super::Remote;

/// The two ends of an in-process connection: what the client reads, and
/// where it writes.
pub(crate) struct Ends {
    pub(crate) from_server: tokio::sync::mpsc::UnboundedReceiver<Message>,
    pub(crate) to_server: tokio::sync::mpsc::UnboundedSender<Message>,
}

/// Runs `app-server` for this process and serves one in-process connection,
/// answering with the client's end of it.
///
/// The server's carrier takes `Frame`s and the client writes JSON-RPC lines;
/// two pumps translate between the representations, so neither side learns
/// about the other.
pub(crate) fn serve(service: Arc<AgentApplicationService>, options: AppServerOptions) -> Ends {
    // The pumps and the server run on the caller's runtime, which is the
    // Agent's: a caller outside one gets a clear panic from `spawn` rather
    // than a connection that never answers.
    let (to_server, mut server_inbound) = tokio::sync::mpsc::unbounded_channel::<Message>();
    let (from_server, client_reads) = tokio::sync::mpsc::unbounded_channel::<Message>();
    let (carrier_outbound, mut frames_out) = tokio::sync::mpsc::unbounded_channel::<
        hanafubuki_agent_app_server_protocol::frame::Frame,
    >();
    let (frames_in, carrier_inbound) = tokio::sync::mpsc::unbounded_channel::<
        hanafubuki_agent_app_server_protocol::frame::Frame,
    >();

    // What the client writes, the server reads. A frame is one line, which
    // is what the server's own carriers decode it with.
    tokio::spawn(async move {
        let mut decoder = hanafubuki_agent_app_server_protocol::frame::LineDecoder::new();
        while let Some(message) = server_inbound.recv().await {
            let Message::Text(text) = message else {
                continue;
            };
            // A line the server cannot read is the client's problem, and it
            // reports it on its own side.
            let (completed, _skipped) = decoder.push(text.as_str().as_bytes());
            for frame in completed {
                if frames_in.send(frame).is_err() {
                    return;
                }
            }
        }
    });

    // What the server writes, the client reads.
    tokio::spawn(async move {
        while let Some(frame) = frames_out.recv().await {
            // The newline stays: it is what the client's decoder splits on.
            let Ok(line) = frame.to_line() else {
                continue;
            };
            if from_server.send(Message::Text(line.into())).is_err() {
                return;
            }
        }
    });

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

    Ends {
        from_server: client_reads,
        to_server,
    }
}

/// This machine's Agent as a backend, reached the way a peer is.
pub(crate) async fn connect(
    service: Arc<AgentApplicationService>,
    options: AppServerOptions,
    config: RemoteConfig,
    app_event_tx: crate::app_event::AppEventSender,
) -> Result<Arc<Remote>, String> {
    let Ends {
        from_server,
        to_server,
    } = serve(service, options);
    let url = "in-process".to_string();
    let client = Arc::new(RemoteAgentService::rejecting(
        config,
        AgentCancellationToken::default(),
    ));
    client
        .connect_over(from_server, to_server, &url)
        .await
        .map_err(|error| format!("the in-process Agent was not reached: {error}"))?;
    let remote = Arc::new(Remote::new(client.clone()));
    // The session's events reach the interface the way a peer's do: the
    // server reports them, and this loop hands them on.
    let events = client
        .subscribe()
        .map_err(|error| format!("the in-process Agent's events: {error}"))?;
    super::forward(events, remote.clone(), app_event_tx);
    Ok(remote)
}

#[cfg(test)]
mod tests;
