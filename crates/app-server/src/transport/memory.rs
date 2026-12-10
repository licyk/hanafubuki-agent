//! A carrier over two in-memory channel pairs, for tests and for a host
//! that embeds the server in its own process.

use std::future::Future;
use std::pin::Pin;

use hanafubuki_agent_app_server_protocol::frame::Frame;

use super::Carrier;

/// A carrier whose frames a test writes and reads.
pub struct MemoryPeer {
    pub carrier: Carrier,
    /// What the test sends the server.
    pub to_server: tokio::sync::mpsc::UnboundedSender<Frame>,
    /// What the server sends the test.
    pub from_server: tokio::sync::mpsc::UnboundedReceiver<Frame>,
}

/// A carrier and the other end of it.
pub fn carrier() -> MemoryPeer {
    let (to_server_tx, to_server) = tokio::sync::mpsc::unbounded_channel();
    let (from_server, from_server_rx) = tokio::sync::mpsc::unbounded_channel();
    let running: Pin<Box<dyn Future<Output = Result<(), String>> + Send>> =
        Box::pin(std::future::pending::<Result<(), String>>());
    MemoryPeer {
        carrier: Carrier {
            management: true,
            inbound: to_server,
            outbound: from_server,
            running,
        },
        to_server: to_server_tx,
        from_server: from_server_rx,
    }
}
