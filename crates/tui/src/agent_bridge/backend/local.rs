//! This machine's Agent, reached as it always was: every call is the
//! facade's own, with nothing between.

use hanafubuki_agent::{
    AgentGeneration, AgentHandle, AgentSessionId, AgentTurnId, AgentUserInputAnswer,
    AgentUserInputRequestId, ApprovalRequestId, ApprovalUserDecision,
};

use super::{AgentBackend, BackendFuture};

/// The Agent this process runs.
pub(crate) struct Local {
    agent: AgentHandle,
}

impl Local {
    pub(crate) fn new(agent: AgentHandle) -> Self {
        Self { agent }
    }
}

impl AgentBackend for Local {
    fn resolve_approval(
        &self,
        session_id: AgentSessionId,
        turn_id: AgentTurnId,
        generation: AgentGeneration,
        request_id: ApprovalRequestId,
        decision: ApprovalUserDecision,
    ) -> BackendFuture<'_, ()> {
        let result = self
            .agent
            .resolve_approval(session_id, turn_id, generation, request_id, decision);
        Box::pin(async move { result.map_err(|error| error.to_string()) })
    }

    fn resolve_user_input(
        &self,
        session_id: AgentSessionId,
        turn_id: AgentTurnId,
        generation: AgentGeneration,
        request_id: AgentUserInputRequestId,
        answers: Vec<AgentUserInputAnswer>,
    ) -> BackendFuture<'_, ()> {
        let result = self
            .agent
            .resolve_user_input(session_id, turn_id, generation, request_id, answers);
        Box::pin(async move { result.map(|_| ()) })
    }
}
