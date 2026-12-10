//! Where each session's events go now.
//!
//! A turn outlives the connection that started it: the Agent keeps running
//! while a client is away, and a reconnecting client takes its sessions back
//! over. So a turn's sink cannot hold the frame channel of the connection it
//! began on — that channel dies with it. It holds this table instead, and
//! each event asks who holds the session at the moment it is emitted.
//!
//! A session still belongs to one connection: the table has one route each,
//! and the events of a session nobody holds go nowhere (the history store
//! keeps them, and `session/resume` hands them back).

use hanafubuki_agent_app_server_protocol::frame::RequestId;
use hanafubuki_agent_app_server_protocol::payload::ClientCapabilities;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicI64, Ordering};

#[derive(Clone, Copy, PartialOrd, Ord, PartialEq, Eq)]
pub(crate) enum Interaction {
    Approval(u64),
    Question(u64),
}

use hanafubuki_agent_app_server_protocol::frame::Frame;
use parking_lot::Mutex;
use tokio::sync::mpsc::UnboundedSender;

/// Which connection holds each session, and how to reach it.
#[derive(Default)]
pub struct Routes {
    inner: Mutex<BTreeMap<u64, Route>>,
    next_request: AtomicI64,
}

struct Route {
    outbound: UnboundedSender<Frame>,
    /// The connection holding it. A sink left over from an earlier connection
    /// finds an owner that is not itself, and stays quiet: the events are the
    /// current holder's, sent once.
    owner: u64,
    capabilities: ClientCapabilities,
    delivered: BTreeSet<Interaction>,
}

impl Routes {
    pub fn new() -> Self {
        Self::default()
    }

    /// Hands `session_id` to `owner`, whose frames go through `outbound`.
    pub(crate) fn hold(
        &self,
        session_id: u64,
        owner: u64,
        outbound: UnboundedSender<Frame>,
        capabilities: ClientCapabilities,
    ) {
        let mut routes = self.inner.lock();
        if routes
            .get(&session_id)
            .is_some_and(|route| route.owner == owner)
        {
            return;
        }
        routes.insert(
            session_id,
            Route {
                outbound,
                owner,
                capabilities,
                delivered: BTreeSet::new(),
            },
        );
    }

    pub(crate) fn interaction(
        &self,
        session: u64,
        request: Interaction,
    ) -> Option<(UnboundedSender<Frame>, bool, RequestId)> {
        let mut routes = self.inner.lock();
        let route = routes.get_mut(&session)?;
        if !route.delivered.insert(request) {
            return None;
        }
        let supported = match request {
            Interaction::Approval(_) => route.capabilities.approval_requests,
            Interaction::Question(_) => route.capabilities.user_questions,
        };
        let id = self.next_request.fetch_sub(1, Ordering::Relaxed) - 1;
        Some((route.outbound.clone(), supported, RequestId::Number(id)))
    }

    pub(crate) fn resolved(&self, session: u64, request: Interaction) {
        if let Some(route) = self.inner.lock().get_mut(&session) {
            route.delivered.remove(&request);
        }
    }

    /// The route of `session_id`, if a connection holds it.
    pub fn route(&self, session_id: u64) -> Option<(UnboundedSender<Frame>, u64)> {
        self.inner
            .lock()
            .get(&session_id)
            .map(|route| (route.outbound.clone(), route.owner))
    }

    /// Forgets the sessions `owner` held: its channel is gone, so a route to
    /// it would only fail.
    pub fn release(&self, owner: u64) {
        self.inner.lock().retain(|_, route| route.owner != owner);
    }
}
