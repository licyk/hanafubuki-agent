use super::{AgentSessionId, Arc, Mutex, Remote, RemoteAgentService, REMOTE_ID_BASE};
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct Ids {
    /// The peer's session id, by this interface's.
    by_local: BTreeMap<u64, u64>,
    /// This interface's id, by the peer's.
    by_peer: BTreeMap<u64, u64>,
    /// The next id this interface hands out. It starts above every local
    /// session's, so the two spaces cannot meet.
    next: u64,
}

impl Remote {
    pub(crate) fn new(service: Arc<RemoteAgentService>) -> Self {
        Self {
            service,
            ids: Mutex::new(Ids {
                next: REMOTE_ID_BASE,
                ..Ids::default()
            }),
        }
    }

    /// The peer's id for `local`, once one was handed out.
    pub(super) fn peer_id(&self, local: AgentSessionId) -> Option<u64> {
        self.ids.lock().by_local.get(&local.value()).copied()
    }

    /// The peer's id for the session the interface shows, which every call
    /// that names a session needs.
    pub(in crate::agent_bridge::backend) fn peer_of(
        &self,
        session_id: AgentSessionId,
    ) -> Result<u64, String> {
        self.peer_id(session_id)
            .ok_or_else(|| format!("session {session_id} is not on the peer"))
    }

    pub(in crate::agent_bridge::backend) fn map_snapshot(
        &self,
        snapshot: &mut hanafubuki_agent::AgentSessionRuntimeSnapshot,
    ) {
        snapshot.id = self.local_id(snapshot.id.value());
        snapshot.parent_session_id = snapshot
            .parent_session_id
            .map(|id| self.local_id(id.value()));
        snapshot.forked_from_session_id = snapshot
            .forked_from_session_id
            .map(|id| self.local_id(id.value()));
    }

    pub(in crate::agent_bridge::backend) fn map_summary(
        &self,
        summary: &mut hanafubuki_agent::AgentSessionSummary,
    ) {
        summary.session_id = self.local_id(summary.session_id.value());
        summary.parent_session_id = summary
            .parent_session_id
            .map(|id| self.local_id(id.value()));
        summary.forked_from_session_id = summary
            .forked_from_session_id
            .map(|id| self.local_id(id.value()));
    }

    /// This interface's id for `peer`, handing one out the first time.
    pub(in crate::agent_bridge::backend) fn local_id(&self, peer: u64) -> AgentSessionId {
        let mut ids = self.ids.lock();
        if let Some(local) = ids.by_peer.get(&peer) {
            return AgentSessionId::new(*local);
        }
        let local = ids.next;
        ids.next += 1;
        ids.by_local.insert(local, peer);
        ids.by_peer.insert(peer, local);
        AgentSessionId::new(local)
    }
}
