//! Reviews and explicit compactions signal the dispatcher when the parent is available again.

use std::collections::BTreeMap;
use std::sync::Arc;

use hanafubuki_agent_kernel::AgentSessionId;
use parking_lot::Mutex;

use super::{Signals, Wakes};

#[derive(Clone, Default)]
pub(crate) struct DeferredWakes(
    Arc<Mutex<BTreeMap<AgentSessionId, usize>>>,
    tokio::sync::watch::Sender<()>,
);

pub(crate) struct ResumeWakes {
    session: AgentSessionId,
    deferred: DeferredWakes,
    signals: Arc<Signals>,
}

impl Wakes {
    pub(crate) fn subscribe_deferrals(&self) -> tokio::sync::watch::Receiver<()> {
        self.deferred.1.subscribe()
    }

    pub(crate) fn defer(&self, session: AgentSessionId) -> ResumeWakes {
        *self.deferred.0.lock().entry(session).or_default() += 1;
        self.deferred.1.send_replace(());
        ResumeWakes {
            session,
            deferred: self.deferred.clone(),
            signals: self.signals.clone(),
        }
    }

    pub(crate) async fn wait_for_deferral(&self, session: AgentSessionId) {
        let mut changes = self.deferred.1.subscribe();
        while self.is_deferred(session) {
            if changes.changed().await.is_err() {
                return;
            }
        }
    }

    pub(crate) fn is_deferred(&self, session: AgentSessionId) -> bool {
        self.deferred.0.lock().contains_key(&session)
    }
}

impl Drop for ResumeWakes {
    fn drop(&mut self) {
        let mut deferred = self.deferred.0.lock();
        if let Some(count) = deferred.get_mut(&self.session) {
            *count -= 1;
            if *count == 0 {
                deferred.remove(&self.session);
                self.deferred.1.send_replace(());
                self.signals.signal(self.session);
            }
        }
    }
}
