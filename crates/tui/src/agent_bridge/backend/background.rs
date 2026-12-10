use super::{BackendFuture, Local, Remote};
use hanafubuki_agent::{
    AgentBackgroundTerminalSnapshot, AgentBackgroundTerminalStopOutcome, AgentSessionId,
};
use hanafubuki_agent_app_server_protocol::{method, payload::SessionIdParams};

pub trait BackgroundBackend {
    fn terminals(
        &self,
        session: AgentSessionId,
    ) -> BackendFuture<'_, Vec<AgentBackgroundTerminalSnapshot>>;
    fn stop_terminals(
        &self,
        session: AgentSessionId,
    ) -> BackendFuture<'_, AgentBackgroundTerminalStopOutcome>;
}

impl BackgroundBackend for Local {
    fn terminals(
        &self,
        session: AgentSessionId,
    ) -> BackendFuture<'_, Vec<AgentBackgroundTerminalSnapshot>> {
        Box::pin(async move {
            self.agent
                .list_background_terminals(session)
                .map_err(|e| e.to_string())
        })
    }

    fn stop_terminals(
        &self,
        session: AgentSessionId,
    ) -> BackendFuture<'_, AgentBackgroundTerminalStopOutcome> {
        let agent = self.agent.clone();
        Box::pin(async move {
            tokio::task::spawn_blocking(move || agent.stop_background_terminals_confirmed(session))
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| e.to_string())
        })
    }
}

impl BackgroundBackend for Remote {
    fn terminals(
        &self,
        session: AgentSessionId,
    ) -> BackendFuture<'_, Vec<AgentBackgroundTerminalSnapshot>> {
        Box::pin(async move {
            self.service
                .request(
                    method::METHOD_BACKGROUND_TERMINALS,
                    &SessionIdParams {
                        session_id: self.peer_of(session)?,
                    },
                )
                .await
        })
    }

    fn stop_terminals(
        &self,
        session: AgentSessionId,
    ) -> BackendFuture<'_, AgentBackgroundTerminalStopOutcome> {
        Box::pin(async move {
            self.service
                .request(
                    method::METHOD_BACKGROUND_STOP_TERMINALS,
                    &SessionIdParams {
                        session_id: self.peer_of(session)?,
                    },
                )
                .await
        })
    }
}
