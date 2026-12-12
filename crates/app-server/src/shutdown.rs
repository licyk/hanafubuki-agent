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
    stopping: watch::Sender<Option<Stop>>,
    pub(crate) local: bool,
    admissions: Mutex<usize>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stop {
    Graceful,
    Forced,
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
        self.request(Stop::Graceful);
    }

    pub fn local_daemon() -> Arc<Self> {
        Arc::new(Self {
            local: true,
            ..Default::default()
        })
    }

    pub(crate) fn request(&self, stop: Stop) {
        self.stopping.send_modify(|state| {
            if *state != Some(Stop::Forced) {
                *state = Some(stop);
            }
        });
    }

    pub fn is_forced(&self) -> bool {
        *self.stopping.borrow() == Some(Stop::Forced)
    }

    pub async fn wait(&self) {
        let _ = self
            .stopping
            .subscribe()
            .wait_for(|stopping| stopping.is_some())
            .await;
    }

    /// Count work from the start of an admission until the runtime owns it.
    pub(crate) fn admit(self: &Arc<Self>) -> Option<Admission> {
        let mut admissions = self.admissions.lock();
        if self.stopping.borrow().is_some() {
            return None;
        }
        *admissions += 1;
        Some(Admission(self.clone()))
    }

    /// Closing existing work may be what lets a draining daemon finish.
    pub(crate) fn admit_cleanup(self: &Arc<Self>) -> Admission {
        *self.admissions.lock() += 1;
        Admission(self.clone())
    }

    pub fn admitting_work(&self) -> bool {
        *self.admissions.lock() != 0
    }
}

#[cfg(test)]
mod tests;
