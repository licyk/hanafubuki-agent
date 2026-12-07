//! What a connection carries on from the service that owns it: the channel a
//! subscriber listens on, and where each driven session has been followed to.
//! Both outlive one connection — that is the point of holding them here — so
//! a reconnect hands the same two to the read loop that replaces the old one.

use std::sync::Arc;

use tokio::sync::broadcast;

use crate::driven::SharedDriven;
use crate::event::RemoteEvent;

/// How many notifications a subscriber may fall behind before it loses the
/// oldest: a subscriber that cannot keep up misses events rather than
/// stalling the connection.
const EVENT_QUEUE: usize = 256;

/// The service's side of a connection.
#[derive(Clone)]
pub(crate) struct Channels {
    pub(crate) events: broadcast::Sender<RemoteEvent>,
    pub(crate) driven: SharedDriven,
}

impl Channels {
    pub(crate) fn new() -> Self {
        let (events, _) = broadcast::channel(EVENT_QUEUE);
        Self {
            events,
            driven: Arc::default(),
        }
    }
}
