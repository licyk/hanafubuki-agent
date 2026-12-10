//! Reviews and explicit compactions signal the dispatcher when the parent is available again.

use std::collections::BTreeMap;
use std::sync::Arc;

use hanafubuki_agent_kernel::AgentSessionId;
use parking_lot::Mutex;

use super::{Signals, Wakes};

#[derive(Clone, Default)]
pub(crate) struct DeferredWakes(Arc<Mutex<BTreeMap<AgentSessionId, usize>>>);

pub(crate) struct ResumeWakes {
    session: AgentSessionId,
    deferred: DeferredWakes,
    signals: Arc<Signals>,
}

impl Wakes {
    pub(crate) fn defer(&self, session: AgentSessionId) -> ResumeWakes {
        *self.deferred.0.lock().entry(session).or_default() += 1;
        ResumeWakes {
            session,
            deferred: self.deferred.clone(),
            signals: self.signals.clone(),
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
                self.signals.signal(self.session);
            }
        }
    }
}
