use super::{AgentSessionId, Arc, Mutex, Remote, RemoteAgentService, REMOTE_ID_BASE};
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct Ids {
    /// The peer's session id, by this interface's.
    by_local: BTreeMap<u64, u64>,
    /// This interface's id, by the peer's.
    by_peer: BTreeMap<u64, u64>,
}

impl Remote {
    pub(crate) fn new(service: Arc<RemoteAgentService>) -> Self {
        Self {
            service,
            ids: Mutex::new(Ids::default()),
            takeovers: Default::default(),
            events: Default::default(),
        }
    }

    pub(in crate::agent_bridge::backend) fn list_params(
        &self,
        mut request: hanafubuki_agent_session_types::AgentSessionListRequest,
    ) -> Result<hanafubuki_agent_app_server_protocol::payload::SessionListParams, String> {
        if let hanafubuki_agent_session_types::AgentSessionParentFilter::ChildrenOf(id) =
            &mut request.parent
        {
            *id = AgentSessionId::new(self.peer_of(*id)?);
        }
        let value = serde_json::to_value(request).map_err(|e| e.to_string())?;
        serde_json::from_value(value).map_err(|e| e.to_string())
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

    pub(in crate::agent_bridge::backend) fn snapshot_for(
        &self,
        peer: u64,
        mut snapshot: hanafubuki_agent_session_types::AgentSessionRuntimeSnapshot,
    ) -> Result<hanafubuki_agent_session_types::AgentSessionRuntimeSnapshot, String> {
        if snapshot.id.value() != peer {
            return Err("the server returned another session's snapshot".into());
        }
        self.map_snapshot(&mut snapshot);
        Ok(snapshot)
    }

    pub(in crate::agent_bridge::backend) fn map_snapshot(
        &self,
        snapshot: &mut hanafubuki_agent_session_types::AgentSessionRuntimeSnapshot,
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
        summary: &mut hanafubuki_agent_session_types::AgentSessionSummary,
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
    pub(crate) fn local_id(&self, peer: u64) -> AgentSessionId {
        let mut ids = self.ids.lock();
        if let Some(local) = ids.by_peer.get(&peer) {
            return AgentSessionId::new(*local);
        }
        static NEXT_SESSION: std::sync::atomic::AtomicU64 =
            std::sync::atomic::AtomicU64::new(REMOTE_ID_BASE);
        let local = NEXT_SESSION.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        ids.by_local.insert(local, peer);
        ids.by_peer.insert(peer, local);
        AgentSessionId::new(local)
    }
}

impl Remote {
    /// Asks the peer to change the session `session` names, and answers with
    /// the session as the peer now has it, under this interface's id. The
    /// peer numbers its sessions its own way, so the id it answers with is
    /// replaced by the one the interface knows.
    pub(super) fn switched<F, Fut>(
        &self,
        session: hanafubuki_agent_session_types::AgentSessionRuntimeSnapshot,
        call: F,
    ) -> super::BackendFuture<'_, hanafubuki_agent_session_types::AgentSessionRuntimeSnapshot>
    where
        F: FnOnce(Arc<RemoteAgentService>, u64) -> Fut + Send + 'static,
        Fut: std::future::Future<Output = Result<serde_json::Value, String>> + Send + 'static,
    {
        let peer = self.peer_id(session.id);
        let service = self.service.clone();
        Box::pin(async move {
            let peer = peer.ok_or_else(|| format!("session {} is not on the peer", session.id))?;
            let snapshot = serde_json::from_value(call(service, peer).await?)
                .map_err(|error| error.to_string())?;
            self.snapshot_for(peer, snapshot)
        })
    }
}
