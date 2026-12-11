//! Construction of the terminal session and its connection-scoped replies.
use super::{
    approvals, backend, children, commands, permissions, status, AgentBridge, ReachedPeer,
};
use crate::app_event::AppEventSender;
use std::sync::Arc;

impl AgentBridge {
    #[cfg(test)]
    pub(crate) fn new(
        runtime: Arc<hanafubuki_agent::AgentRuntime>,
        agent: hanafubuki_agent::AgentHandle,
        model: Option<String>,
        role: Option<String>,
        app_event_tx: AppEventSender,
    ) -> Self {
        Self::with_backend(
            agent.runtime().clone(),
            model,
            role,
            app_event_tx,
            Arc::new(backend::Local::new(agent, runtime.clone())),
        )
    }

    pub(crate) fn with_backend(
        io: hanafubuki_agent_runtime::ContainedRuntime,
        model: Option<String>,
        role: Option<String>,
        app_event_tx: AppEventSender,
        backend: Arc<dyn backend::AgentBackend>,
    ) -> Self {
        Self {
            io,
            input_read: 0,
            followed_inputs: Default::default(),
            last_followed_start: None,
            mention_search: Default::default(),
            local_daemon: None,
            restart_local_daemon: None,
            connection_profile: Default::default(),
            active_endpoint: None,
            launch_roots: Vec::new(),
            launch_instructions: None,
            peers: vec![ReachedPeer {
                url: None,
                backend: backend.clone(),
                session: None,
                roots: Vec::new(),
            }],
            backend: backend.clone(),
            session_id: None,
            model,
            role,
            pending_title: None,
            pending_permissions: (None, None),
            creating: None,
            app_event_tx: app_event_tx.for_backend(&backend),
            turn: None,
            turn_running: false,
            page_size: commands::REPLAYED_ITEMS,
            mcp_login: None,
            status: status::StatusCache::default(),
            review: None,
            denials: permissions::RecentDenials::default(),
            pending_worktree: None,
            pending_remote_workspace: None,
            children: children::ChildRequests::default(),
            peer_approvals: Arc::new(approvals::PeerApprovals::default()),
            peer_questions: Arc::new(approvals::PeerQuestions::default()),
            following: None,
            waking: None,
            missed_wake: false,
            watch_only: false,
        }
    }
}
