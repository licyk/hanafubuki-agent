//! The process's own end, as a connection asks for it.
//!
//! `shutdown` on one connection ends that connection: a client that is done
//! leaves, and the server keeps serving whoever else arrives. A process that
//! serves several — the daemon — has to be told as a whole, or `stop` would
//! end the caller's connection and the next one would be served as if nothing
//! had happened.

use std::sync::Arc;

use parking_lot::Mutex;
use tokio::sync::watch;

/// Process-wide drain state shared by the listener and its connections.
#[derive(Default)]
pub struct ShutdownSignal {
    stopping: watch::Sender<bool>,
    admissions: Mutex<usize>,
}

pub(crate) struct Admission(Arc<ShutdownSignal>);

impl Drop for Admission {
    fn drop(&mut self) {
        *self.0.admissions.lock() -= 1;
    }
}

impl ShutdownSignal {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub fn notify(&self) {
        self.stopping.send_replace(true);
    }

    pub async fn wait(&self) {
        let _ = self
            .stopping
            .subscribe()
            .wait_for(|stopping| *stopping)
            .await;
    }

    /// Count work from the start of an admission until the runtime owns it.
    pub(crate) fn admit(self: &Arc<Self>) -> Option<Admission> {
        let mut admissions = self.admissions.lock();
        if *self.stopping.borrow() {
            return None;
        }
        *admissions += 1;
        Some(Admission(self.clone()))
    }

    pub fn admitting_work(&self) -> bool {
        *self.admissions.lock() != 0
    }
}

#[cfg(test)]
mod tests;
