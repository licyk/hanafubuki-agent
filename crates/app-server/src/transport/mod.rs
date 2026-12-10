//! Carriers: how frames reach the server and leave it. A carrier reads and
//! writes lines and knows nothing about what a frame means, so swapping one
//! for another leaves the protocol as it is.

pub mod memory;
pub mod socket;
pub mod stdio;
pub mod websocket;

use std::future::Future;
use std::pin::Pin;

use hanafubuki_agent_app_server_protocol::frame::Frame;

/// What a carrier hands the server: the frames it read, and where the
/// server's go.
pub struct Carrier {
    /// Whether this authenticated transport can administer the serving instance.
    pub management: bool,
    /// Each inbound frame, in order; the channel closing is the peer's end.
    pub inbound: tokio::sync::mpsc::UnboundedReceiver<Frame>,
    /// Where the server puts its frames. A carrier whose peer went closes
    /// it, and the server stops.
    pub outbound: tokio::sync::mpsc::UnboundedSender<Frame>,
    /// The work the carrier needs done beside the frames: reading the
    /// socket, and writing what the server hands it. Complete after flushing
    /// the final server.shutdown notification. In-memory channels are already flushed.
    pub running: Pin<Box<dyn Future<Output = Result<(), String>> + Send>>,
}
