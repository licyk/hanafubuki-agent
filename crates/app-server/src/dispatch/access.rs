//! Which connection may read or write a session, and the server-wide
//! notices: a subscriber of a session reads it, and in exclusive control
//! only its controller writes. Settings and interface changes go to every
//! connection as a notice to read again.

use super::*;

impl AppServer {
    /// The session a connection follows: it subscribes, so it reads the
    /// session's events and status; a sub-agent's session it follows too,
    /// through the root of its tree, though it never resumed the sub-agent.
    pub(super) fn subscribed(&self, session_id: u64) -> Result<AgentSessionId, RpcError> {
        if !self.routes.subscribes(session_id, self.connection)
            && !self.follows_through_root(session_id)
        {
            return Err(RpcError::invalid_params(
                "sessionId",
                format!("this connection does not follow session {session_id}"),
            ));
        }
        Ok(AgentSessionId::new(session_id))
    }

    /// Whether this connection subscribes to the root of `session_id`'s
    /// tree: a sub-agent's session is followed by whoever follows its root.
    fn follows_through_root(&self, session_id: u64) -> bool {
        let mut session = AgentSessionId::new(session_id);
        while let Some(parent) = self
            .agent
            .snapshot(session)
            .ok()
            .and_then(|snapshot| snapshot.parent_session_id)
        {
            session = parent;
        }
        session.value() != session_id && self.routes.subscribes(session.value(), self.connection)
    }

    /// The session a connection may write to: it subscribes, and in
    /// exclusive control it is the controller.
    pub(super) fn controlled(&self, session_id: u64) -> Result<AgentSessionId, RpcError> {
        let session = self.subscribed(session_id)?;
        if !self.routes.may_write(session_id, self.connection) {
            return Err(RpcError::new(
                hanafubuki_agent_app_server_protocol::error::SESSION_READ_ONLY,
                format!(
                    "session {session_id} is read-only for this connection: another connection holds exclusive control"
                ),
            ));
        }
        Ok(session)
    }

    pub(super) fn known(&self, session_id: u64) -> Result<AgentSessionId, RpcError> {
        self.subscribed(session_id)
    }

    /// Joins `session_id`: this connection subscribes to it, and its events
    /// go here from now on alongside any other subscribers.
    pub(super) fn hold(&mut self, session_id: AgentSessionId) {
        if let Some(outbound) = &self.outbound {
            self.routes.hold(
                session_id.value(),
                self.connection,
                outbound.clone(),
                self.capabilities.clone(),
            );
        }
    }

    /// Tells every connection following the server's settings that they
    /// changed and are to be read again, at the next revision of this
    /// process's settings changes.
    pub(super) fn settings_changed(&self) {
        let revision = self.routes.next_settings_revision();
        self.broadcast_all(method::METHOD_SETTINGS_CHANGED, revision);
    }

    /// Tells every connection that the interface state changed and is to be
    /// read again, at the interface state's current revision.
    pub(super) fn interface_changed(&self) {
        let revision = self.agent.interface_state_revision();
        self.broadcast_all(method::METHOD_INTERFACE_CHANGED, revision);
    }

    /// Sends a `method` notification carrying `revision` to every connection
    /// of this process: these changes belong to the server, not to one
    /// session.
    pub(super) fn broadcast_all(&self, method: &str, revision: u64) {
        self.routes.broadcast_all(Frame::notification(
            method,
            Some(serde_json::json!({ "revision": revision })),
        ));
    }

    pub(super) fn status(&self, session_id: u64, status: SessionStatus) {
        if let Ok(params) = serde_json::to_value(SessionStatusParams { session_id, status }) {
            self.routes.broadcast(
                session_id,
                Frame::notification(method::METHOD_SESSION_STATUS, Some(params)),
            );
        }
    }

    /// `interface/patch`: the interface state is written, and every
    /// connection is told to read it again.
    pub(super) fn patch_interface(&self, params: Option<Value>) -> Result<Value, RpcError> {
        let patch = decode(params)?;
        self.agent
            .patch_interface_state(patch)
            .map_err(RpcError::internal)?;
        self.interface_changed();
        to_value(())
    }

    /// `settings/tui-patch`: the TUI preferences are written, and every
    /// connection is told to read them again.
    pub(super) async fn tui_patch(&self, params: Option<Value>) -> Result<Value, RpcError> {
        let preferences = self
            .agent
            .write_tui_preferences(decode(params)?)
            .await
            .map_err(RpcError::internal)?;
        self.settings_changed();
        to_value(preferences)
    }
}
