//! Where each session's events go now.
//!
//! A turn outlives the connection that started it: the Agent keeps running
//! while a client is away, and a reconnecting client joins its sessions
//! again. So a turn's sink cannot hold the frame channel of the connection it
//! began on — that channel dies with it. It holds this table instead, and
//! each event asks which connections follow the session at the moment it is
//! emitted.
//!
//! Several connections may follow one session at once: every subscriber gets
//! the session's events and status. By default every subscriber may also
//! write to the session; in exclusive control only the controller may, and
//! the other subscribers read. The events of a session nobody follows go
//! nowhere (the history store keeps them, and `session/resume` hands them
//! back).

use hanafubuki_agent_app_server_protocol::frame::RequestId;
use hanafubuki_agent_app_server_protocol::payload::{
    ClientCapabilities, SessionControlChangedParams, SessionControlMode, SessionControlState,
};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};

#[derive(Clone, Copy, PartialOrd, Ord, PartialEq, Eq)]
pub(crate) enum Interaction {
    Approval(u64),
    Question(u64),
}

use hanafubuki_agent_app_server_protocol::frame::Frame;
use parking_lot::Mutex;
use tokio::sync::mpsc::UnboundedSender;

/// Which connections follow each session, their control, and how to reach
/// them.
#[derive(Default)]
pub struct Routes {
    inner: Mutex<BTreeMap<u64, Route>>,
    /// Every connection of this process, by its number: the server-wide
    /// notifications (settings and interface changes) go to all of them,
    /// whether or not they follow a session.
    connections: Mutex<BTreeMap<u64, UnboundedSender<Frame>>>,
    next_request: AtomicI64,
    /// How many times this process announced a settings or an interface
    /// change; each broadcast carries the next number.
    settings_changes: AtomicU64,
    children: Mutex<BTreeMap<u64, u64>>,
}

pub(crate) struct InteractionRoute {
    pub(crate) outbound: UnboundedSender<Frame>,
    pub(crate) display_session: Option<u64>,
    pub(crate) supported: bool,
    pub(crate) id: RequestId,
}

struct Route {
    /// Every connection following the session, by its number.
    subscribers: BTreeMap<u64, Subscriber>,
    /// Shared, or exclusive with one controller that may write.
    mode: SessionControlMode,
    /// The connection that holds exclusive control.
    controller: Option<u64>,
    /// Interactions delivered to the subscribers once, so a resumed
    /// connection does not get a second copy of a request already asked.
    delivered: BTreeSet<(u64, Interaction)>,
}

struct Subscriber {
    outbound: UnboundedSender<Frame>,
    capabilities: ClientCapabilities,
}

impl Route {
    fn may_write(&self, connection: u64) -> bool {
        match self.mode {
            SessionControlMode::Shared => self.subscribers.contains_key(&connection),
            SessionControlMode::Exclusive => self.controller == Some(connection),
        }
    }
}

impl Routes {
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers `connection`'s channel for the server-wide notifications.
    pub(crate) fn connect(&self, connection: u64, outbound: UnboundedSender<Frame>) {
        self.connections.lock().insert(connection, outbound);
    }

    /// Adds `owner` to `session_id`'s subscribers, whose frames go through
    /// `outbound`. A connection already subscribed keeps its place and takes
    /// the new channel; a new session starts shared.
    pub(crate) fn hold(
        &self,
        session_id: u64,
        owner: u64,
        outbound: UnboundedSender<Frame>,
        capabilities: ClientCapabilities,
    ) {
        let mut routes = self.inner.lock();
        let route = routes.entry(session_id).or_insert_with(|| Route {
            subscribers: BTreeMap::new(),
            mode: SessionControlMode::Shared,
            controller: None,
            delivered: BTreeSet::new(),
        });
        route.subscribers.insert(
            owner,
            Subscriber {
                outbound,
                capabilities,
            },
        );
    }

    /// How `connection` sees the control of `session_id`: shared or
    /// exclusive, and whether it may write.
    pub(crate) fn control_state(&self, session_id: u64, connection: u64) -> SessionControlState {
        let routes = self.inner.lock();
        let dest = self.destination(session_id, &routes);
        match routes.get(&dest) {
            Some(route) => SessionControlState {
                mode: route.mode,
                can_write: route.may_write(connection),
            },
            None => SessionControlState::default(),
        }
    }

    /// Whether `connection` subscribes to `session_id` (directly or through
    /// the child's root).
    pub(crate) fn subscribes(&self, session_id: u64, connection: u64) -> bool {
        let routes = self.inner.lock();
        let dest = self.destination(session_id, &routes);
        routes
            .get(&dest)
            .is_some_and(|route| route.subscribers.contains_key(&connection))
    }

    /// Whether `connection` may write to `session_id`: it subscribes, and in
    /// exclusive control it is the controller.
    pub(crate) fn may_write(&self, session_id: u64, connection: u64) -> bool {
        let routes = self.inner.lock();
        let dest = self.destination(session_id, &routes);
        routes
            .get(&dest)
            .is_some_and(|route| route.may_write(connection))
    }

    /// Sets `session_id`'s control mode from `connection`, and returns the
    /// state every subscriber should be told about: `(connection, state)`,
    /// plus whether the previous exclusive controller (another connection)
    /// lost control. Shared lets every subscriber write; exclusive makes
    /// `connection` the controller. `None` when `connection` does not
    /// subscribe.
    pub(crate) fn control(
        &self,
        session_id: u64,
        connection: u64,
        mode: SessionControlMode,
    ) -> Option<ControlChange> {
        let mut routes = self.inner.lock();
        let dest = self.destination(session_id, &routes);
        let route = routes.get_mut(&dest)?;
        if !route.subscribers.contains_key(&connection) {
            return None;
        }
        let previous_controller = route.controller;
        route.mode = mode;
        route.controller = match mode {
            SessionControlMode::Shared => None,
            SessionControlMode::Exclusive => Some(connection),
        };
        let lost = previous_controller.filter(|old| *old != connection);
        let states = route
            .subscribers
            .keys()
            .map(|subscriber| {
                (
                    *subscriber,
                    SessionControlState {
                        mode,
                        can_write: route.may_write(*subscriber),
                    },
                )
            })
            .collect();
        Some(ControlChange { lost, states })
    }

    /// Sends `frame` to every connection subscribed to `session_id`.
    pub(crate) fn broadcast(&self, session_id: u64, frame: Frame) {
        for outbound in self.outbounds(session_id) {
            let _ = outbound.send(frame.clone());
        }
    }

    /// Sends `frame` to every connection of this process, whichever
    /// sessions it follows.
    pub(crate) fn broadcast_all(&self, frame: Frame) {
        let outbounds: Vec<UnboundedSender<Frame>> =
            self.connections.lock().values().cloned().collect();
        for outbound in outbounds {
            let _ = outbound.send(frame.clone());
        }
    }

    /// The next settings change revision of this process.
    pub(crate) fn next_settings_revision(&self) -> u64 {
        self.settings_changes.fetch_add(1, Ordering::Relaxed) + 1
    }

    /// Sends `frame` to one connection of `session_id`'s subscribers.
    pub(crate) fn send_to(&self, session_id: u64, connection: u64, frame: Frame) {
        let outbound = {
            let routes = self.inner.lock();
            let dest = self.destination(session_id, &routes);
            routes
                .get(&dest)
                .and_then(|route| route.subscribers.get(&connection))
                .map(|subscriber| subscriber.outbound.clone())
        };
        if let Some(outbound) = outbound {
            let _ = outbound.send(frame);
        }
    }

    /// Every frame channel following `session_id` (or the root a child
    /// session's events go to).
    pub(crate) fn outbounds(&self, session_id: u64) -> Vec<UnboundedSender<Frame>> {
        let routes = self.inner.lock();
        let dest = self.destination(session_id, &routes);
        routes
            .get(&dest)
            .map(|route| {
                route
                    .subscribers
                    .values()
                    .map(|subscriber| subscriber.outbound.clone())
                    .collect()
            })
            .unwrap_or_default()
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

    /// The interactions of `session` go to every subscriber that can answer,
    /// or only to `only` when it names one (a connection that just resumed
    /// gets the pending request again). An interaction is delivered once:
    /// a second call for the same one returns nothing.
    pub(crate) fn interaction(
        &self,
        session: u64,
        request: Interaction,
        only: Option<u64>,
    ) -> Vec<InteractionRoute> {
        let mut routes = self.inner.lock();
        let dest = self.destination(session, &routes);
        let Some(route) = routes.get_mut(&dest) else {
            return Vec::new();
        };
        if only.is_none() && !route.delivered.insert((session, request)) {
            return Vec::new();
        }
        let subscribers: Vec<(UnboundedSender<Frame>, ClientCapabilities)> = route
            .subscribers
            .iter()
            .filter(|(connection, _)| only.is_none_or(|target| target == **connection))
            .map(|(_, subscriber)| (subscriber.outbound.clone(), subscriber.capabilities.clone()))
            .collect();
        if subscribers.is_empty() {
            return Vec::new();
        }
        let number = self.next_request.fetch_sub(1, Ordering::Relaxed) - 1;
        subscribers
            .into_iter()
            .map(|(outbound, capabilities)| {
                let supported = match request {
                    Interaction::Approval(_) => capabilities.approval_requests,
                    Interaction::Question(_) => capabilities.user_questions,
                };
                InteractionRoute {
                    outbound,
                    display_session: (dest != session).then_some(dest),
                    supported,
                    id: RequestId::Number(number),
                }
            })
            .collect()
    }

    pub(crate) fn resolved(&self, session: u64, request: Interaction) {
        let mut routes = self.inner.lock();
        let dest = self.destination(session, &routes);
        if let Some(route) = routes.get_mut(&dest) {
            route.delivered.remove(&(session, request));
        }
    }

    /// Forgets `owner`: its subscription is gone, and a session it held under
    /// exclusive control goes back to shared so the remaining subscribers
    /// can still drive it. Returns the sessions whose control changed, with
    /// their new state per remaining subscriber.
    pub fn release(&self, owner: u64) -> Vec<(u64, ControlChange)> {
        self.connections.lock().remove(&owner);
        let mut routes = self.inner.lock();
        let mut changed = Vec::new();
        routes.retain(|session, route| {
            route.subscribers.remove(&owner);
            if route.subscribers.is_empty() {
                return false;
            }
            if route.mode == SessionControlMode::Exclusive && route.controller == Some(owner) {
                route.mode = SessionControlMode::Shared;
                route.controller = None;
                let states = route
                    .subscribers
                    .keys()
                    .map(|subscriber| {
                        (
                            *subscriber,
                            SessionControlState {
                                mode: SessionControlMode::Shared,
                                can_write: true,
                            },
                        )
                    })
                    .collect();
                changed.push((*session, ControlChange { lost: None, states }));
            }
            true
        });
        changed
    }
}

/// A control change to tell the subscribers about: `lost` names the previous
/// exclusive controller that was displaced by another connection, and
/// `states` is each subscriber's new state.
pub struct ControlChange {
    pub(crate) lost: Option<u64>,
    pub(crate) states: Vec<(u64, SessionControlState)>,
}

impl ControlChange {
    /// Sends the `session.controlChanged` notifications this change stands
    /// for, and `session.controlLost` to the displaced controller.
    pub(crate) fn notify(&self, routes: &Routes, session_id: u64) {
        if let Some(lost) = self.lost {
            routes.send_to(
                session_id,
                lost,
                Frame::notification(
                    hanafubuki_agent_app_server_protocol::method::METHOD_SESSION_CONTROL_LOST,
                    Some(serde_json::json!({"sessionId": session_id})),
                ),
            );
        }
        for (connection, state) in &self.states {
            let params = SessionControlChangedParams {
                session_id,
                mode: state.mode,
                can_write: state.can_write,
            };
            if let Ok(params) = serde_json::to_value(params) {
                routes.send_to(
                    session_id,
                    *connection,
                    Frame::notification(
                        hanafubuki_agent_app_server_protocol::method::METHOD_SESSION_CONTROL_CHANGED,
                        Some(params),
                    ),
                );
            }
        }
    }
}
