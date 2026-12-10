//! Wake: a session that ended its turn while its background work runs is
//! resumed by itself when that work reports. A sub-agent's end or message
//! is queued on its parent's durable wake queue (the kernel's); the
//! dispatcher (`dispatcher.rs`), the observer of the core row `agent-wake`,
//! sees an event queued on an idle session, and a turn that ended with
//! events left, and wakes the session. A root is woken by its host: it is
//! told [`AgentBackgroundEvent::Woken`] and submits the woken turn
//! (`AgentApplicationService::submit_wake_turn_with_sink`), with a sink of
//! its choice, or leaves the events for the session's next turn. A person's
//! interrupt of a root's turn, or more than [`MAXIMUM_WOKEN_TURNS`] woken
//! turns since the person's last message, pauses its wakes until their next
//! message (`pause.rs`).
//!
//! The host also reads what a root's tree holds open
//! ([`AgentBackgroundTasks`], `tasks.rs`) and is told when that changes
//! ([`AgentBackgroundEvent::Changed`], `feed.rs`), and what a sub-agent's
//! turn asks of a person ([`AgentBackgroundEvent::Child`], `child.rs`).

mod child;
mod defer;
mod dispatcher;
mod feed;
mod pause;
mod tasks;

use std::sync::Arc;

pub(crate) use self::dispatcher::{wake_plugin, Signals};
pub(crate) use self::feed::Feed;
pub(crate) use self::pause::Pauses;
pub use self::pause::{AgentWakePause, AgentWakeState, MAXIMUM_WOKEN_TURNS};
pub(crate) use self::tasks::root_of;
pub use self::tasks::{AgentBackgroundStatus, AgentBackgroundTasks, AgentBackgroundTerminal};
use crate::plugins::SubagentRuns;

pub use hanafubuki_agent_client_types::AgentBackgroundEvent;

/// Where the Agent tells its host about the sessions' background work,
/// installed at launch.
pub trait AgentBackgroundEventSink: Send + Sync {
    /// Bounded, non-blocking work, as `AgentEventSink::emit`.
    fn event(&self, event: AgentBackgroundEvent);
}

/// A host that is told nothing: the events wait for each session's next
/// turn.
pub struct NoopAgentBackgroundEventSink;

impl AgentBackgroundEventSink for NoopAgentBackgroundEventSink {
    fn event(&self, _event: AgentBackgroundEvent) {}
}

/// What the facade, the dispatcher and the `subagents` plugin share: the
/// host's sink, the roots' pauses, the feed's hints, and the sub-agents
/// this instance runs (which outlive the plugin's restarts).
#[derive(Clone)]
pub(crate) struct Wakes {
    deferred: defer::DeferredWakes,
    pub(crate) sink: Arc<dyn AgentBackgroundEventSink>,
    pub(crate) pauses: Pauses,
    pub(crate) feed: Arc<Feed>,
    pub(crate) runs: SubagentRuns,
    pub(crate) signals: Arc<Signals>,
}

impl Wakes {
    pub(crate) fn new(sink: Arc<dyn AgentBackgroundEventSink>) -> Self {
        let feed = Arc::new(Feed::default());
        let signals = Arc::new(Signals::default());
        Self {
            sink,
            deferred: Default::default(),
            pauses: Pauses::default(),
            runs: SubagentRuns::new(feed.clone(), signals.clone()),
            signals,
            feed,
        }
    }
}
