//! The process's own end, as a connection asks for it.
//!
//! `shutdown` on one connection ends that connection: a client that is done
//! leaves, and the server keeps serving whoever else arrives. A process that
//! serves several — the daemon — has to be told as a whole, or `stop` would
//! end the caller's connection and the next one would be served as if nothing
//! had happened.

use std::sync::Arc;

use tokio::sync::Notify;

/// A process-wide stop, awaited by whoever owns the listener.
#[derive(Default)]
pub struct ShutdownSignal {
    notify: Notify,
}

impl ShutdownSignal {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Says the process is ending.
    pub fn notify(&self) {
        self.notify.notify_waiters();
    }

    /// Waits until it is.
    pub async fn wait(&self) {
        self.notify.notified().await;
    }
}
