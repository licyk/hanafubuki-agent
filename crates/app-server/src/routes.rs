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
    children: Mutex<BTreeMap<u64, u64>>,
}

pub(crate) struct InteractionRoute {
    pub(crate) outbound: UnboundedSender<Frame>,
    pub(crate) display_session: Option<u64>,
    pub(crate) supported: bool,
    pub(crate) id: RequestId,
}

struct Route {
    outbound: UnboundedSender<Frame>,
    /// The connection holding it. A sink left over from an earlier connection
    /// finds an owner that is not itself, and stays quiet: the events are the
    /// current holder's, sent once.
    owner: u64,
    capabilities: ClientCapabilities,
    delivered: BTreeSet<(u64, Interaction)>,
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
        let previous = routes.insert(
            session_id,
            Route {
                outbound,
                owner,
                capabilities,
                delivered: BTreeSet::new(),
            },
        );
        if let Some(previous) = previous {
            let _ = previous.outbound.send(Frame::notification(
                hanafubuki_agent_app_server_protocol::method::METHOD_SESSION_CONTROL_LOST,
                Some(serde_json::json!({"sessionId":session_id})),
            ));
        }
    }

    pub(crate) fn follow_child(&self, child: u64, root: u64) {
        self.children.lock().insert(child, root);
    }

    pub(crate) fn finish_child(&self, child: u64) {
        self.children.lock().remove(&child);
    }

    pub(crate) fn children_of(&self, root: u64) -> Vec<u64> {
        self.children
            .lock()
            .iter()
            .filter_map(|(child, parent)| (*parent == root).then_some(*child))
            .collect()
    }

    fn destination(&self, session: u64, routes: &BTreeMap<u64, Route>) -> u64 {
        if routes.contains_key(&session) {
            return session;
        }
        self.children
            .lock()
            .get(&session)
            .copied()
            .unwrap_or(session)
    }

    pub(crate) fn interaction_route(&self, session: u64) -> Option<(UnboundedSender<Frame>, u64)> {
        let routes = self.inner.lock();
        let dest = self.destination(session, &routes);
        routes
            .get(&dest)
            .map(|route| (route.outbound.clone(), route.owner))
    }

    pub(crate) fn interaction(
        &self,
        session: u64,
        request: Interaction,
    ) -> Option<InteractionRoute> {
        let mut routes = self.inner.lock();
        let dest = self.destination(session, &routes);
        let route = routes.get_mut(&dest)?;
        if !route.delivered.insert((session, request)) {
            return None;
        }
        let supported = match request {
            Interaction::Approval(_) => route.capabilities.approval_requests,
            Interaction::Question(_) => route.capabilities.user_questions,
        };
        let id = self.next_request.fetch_sub(1, Ordering::Relaxed) - 1;
        Some(InteractionRoute {
            outbound: route.outbound.clone(),
            display_session: (dest != session).then_some(dest),
            supported,
            id: RequestId::Number(id),
        })
    }

    pub(crate) fn resolved(&self, session: u64, request: Interaction) {
        let mut routes = self.inner.lock();
        let dest = self.destination(session, &routes);
        if let Some(route) = routes.get_mut(&dest) {
            route.delivered.remove(&(session, request));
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
