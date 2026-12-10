//! Where the interface's calls go: the Agent on this machine, or one driven
//! over the app-server protocol on another.
//!
//! The bridge drives one session at a time, and each call it makes on that
//! session is a method here. [`Local`] passes it to the facade unchanged; the
//! remote backend sends the same intent as the protocol's method, so the
//! interface reads and writes a peer's Agent as it does its own.
//!
//! The calls are added as their callers move: a method exists here only once
//! the bridge makes it, so the trait never describes a path that is not yet
//! taken.

mod search;
pub use search::FileSearchBackend;
mod background;
pub use background::BackgroundBackend;
mod workspace;
pub use workspace::WorkspaceBackend;
mod transcript;
pub use transcript::TranscriptBackend;
mod session_features;
pub use session_features::SessionFeatures;
mod side;
pub use side::SideBackend;
#[cfg(test)]
mod local;
mod review;
pub use review::ReviewBackend;
mod presentation;
pub use presentation::PresentationBackend;
mod mcp;
pub use mcp::McpOAuthBackend;
mod settings;
pub use settings::SettingsBackend;
mod turns;
pub use turns::TurnBackend;
pub(crate) mod remote;

#[cfg(test)]
pub(crate) use local::Local;
pub(crate) use remote::Remote;

use std::future::Future;
use std::pin::Pin;

use hanafubuki_agent::{
    AgentGeneration, AgentSessionId, AgentSessionMode, AgentSessionRuntimeSnapshot, AgentTurnId,
    AgentUserInputAnswer, AgentUserInputRequestId, ApprovalRequestId, ApprovalUserDecision,
};

/// A future the backend returns, boxed so the trait stays object-safe: the
/// interface holds one `Arc<dyn AgentBackend>`.
/// A backend's answer, boxed so the trait stays object-safe: the interface
/// holds one `Arc<dyn TuiBackend>`.
pub type BackendFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, String>> + Send + 'a>>;

/// How a review ended, as a backend can tell it apart: a cancellation is the
/// person's interrupt, not a failure, and a review that cannot run says why.
pub type ReviewRun = hanafubuki_agent_app_server_protocol::payload::ReviewOutcome<
    Box<hanafubuki_agent::AgentReviewOutput>,
>;

/// What `/permissions` reports, from the three answers a backend has: the
/// session's own mode, the Agent's configured one, and the sandbox in effect
/// with what this machine can give it. Both backends build it here, so a
/// local and a remote session read the same way.
#[cfg(test)]
pub(crate) fn permission_result(
    permission: Option<hanafubuki_agent::AgentPermissionMode>,
    configured: hanafubuki_agent::AgentPermissionMode,
    own_sandbox: Option<hanafubuki_agent::AgentSandboxMode>,
    configured_sandbox: Option<hanafubuki_agent::AgentSandboxMode>,
    status: hanafubuki_agent::sandbox::SandboxStatus,
) -> hanafubuki_agent_app_server_protocol::payload::SessionPermissionModesResult {
    use hanafubuki_agent_app_server_protocol::payload::SessionPermissionModesResult;
    let name = |value: serde_json::Value| value.as_str().map(str::to_string).unwrap_or_default();
    SessionPermissionModesResult {
        windows_setup: cfg!(windows),
        permission: permission
            .map(|mode| name(serde_json::to_value(mode).unwrap_or(serde_json::Value::Null))),
        configured: name(serde_json::to_value(configured).unwrap_or(serde_json::Value::Null)),
        sandbox_override: own_sandbox
            .map(|mode| name(serde_json::to_value(mode).unwrap_or(serde_json::Value::Null))),
        sandbox: name(
            serde_json::to_value(
                own_sandbox
                    .or(configured_sandbox)
                    .unwrap_or_else(hanafubuki_agent::sandbox::platform_default_mode),
            )
            .unwrap_or(serde_json::Value::Null),
        ),
        sandbox_available: matches!(
            status,
            hanafubuki_agent::sandbox::SandboxStatus::Available { .. }
        ),
        sandbox_reason: match status {
            hanafubuki_agent::sandbox::SandboxStatus::Unavailable { reason } => Some(reason),
            _ => None,
        },
    }
}

/// What the Memory tab reads of a session's contribution, from the two values
/// the facade answers with.
#[cfg(test)]
pub(crate) fn contribution_result(
    mode: hanafubuki_agent::AgentMemoryContributionMode,
    revision: u64,
) -> hanafubuki_agent_app_server_protocol::payload::MemoryContributionResult {
    use hanafubuki_agent_app_server_protocol::payload::MemoryContributionResult;
    MemoryContributionResult {
        mode: serde_json::to_value(mode)
            .ok()
            .and_then(|value| value.as_str().map(str::to_string))
            .unwrap_or_default(),
        revision,
    }
}

/// What the interface asks of whichever Agent it drives.
pub trait AgentBackend:
    SideBackend
    + FileSearchBackend
    + SessionFeatures
    + TranscriptBackend
    + WorkspaceBackend
    + BackgroundBackend
    + ReviewBackend
    + PresentationBackend
    + McpOAuthBackend
    + SettingsBackend
    + TurnBackend
    + Send
    + Sync
{
    /// Whether this backend drives a peer rather than this machine's Agent.
    /// What a caller asks before using something only this machine has — a
    /// worktree, a local document.
    fn is_remote(&self) -> bool;
    fn maintenance(
        &self,
        action: crate::TuiMaintenanceAction,
    ) -> BackendFuture<'_, hanafubuki_agent_app_server_protocol::maintenance::MaintenanceReport>;

    fn windows_setup(&self) -> bool;
    fn stopped_reason(&self) -> Option<String> {
        None
    }
    fn needs_wake(&self, _id: AgentSessionId) -> bool {
        false
    }
    fn submit_wake(
        &self,
        _id: AgentSessionId,
        _sink: std::sync::Arc<dyn hanafubuki_agent::AgentEventSink>,
    ) -> BackendFuture<'_, Option<hanafubuki_agent::AgentWakeTurnAccepted>> {
        Box::pin(async { Ok(None) })
    }

    /// The session number the model can use in a thread reference.
    fn thread_id(&self, session: AgentSessionId) -> Result<u64, String> {
        Ok(session.value())
    }

    /// Maps a session number supplied on the command line into this interface.
    fn display_session_id(&self, number: u64) -> AgentSessionId {
        AgentSessionId::new(number)
    }

    /// What the header says about it.
    fn label(&self) -> String;

    /// Opens the connection again when it dropped, keeping what this backend
    /// already knows: a peer's session ids stay the ones the interface holds,
    /// which is what lets the session shown be taken back over.
    fn reconnect(&self) -> BackendFuture<'_, ()>;

    /// Makes a session, as `mode` and `role` narrow it.
    fn create_session(
        &self,
        mode: AgentSessionMode,
        role: Option<String>,
        model: Option<String>,
        roots: Option<Vec<String>>,
    ) -> BackendFuture<'_, AgentSessionRuntimeSnapshot>;

    /// The session's events after `after`, for a transcript the interface
    /// `session` switched to `model` on its own Provider.
    fn set_session_model(
        &self,
        provider_id: String,
        session: AgentSessionRuntimeSnapshot,
        model: String,
    ) -> BackendFuture<'_, AgentSessionRuntimeSnapshot>;

    /// `session` switched to `mode`.
    fn set_session_mode(
        &self,
        session: AgentSessionRuntimeSnapshot,
        mode: AgentSessionMode,
    ) -> BackendFuture<'_, AgentSessionRuntimeSnapshot>;

    /// `session` switched to the role `role` names, `None` for `default`.
    fn set_session_role(
        &self,
        session: AgentSessionRuntimeSnapshot,
        role: Option<String>,
    ) -> BackendFuture<'_, AgentSessionRuntimeSnapshot>;

    /// `session`'s reasoning effort, `None` for the Provider's default.
    fn set_session_effort(
        &self,
        session: AgentSessionRuntimeSnapshot,
        effort: Option<hanafubuki_agent::ModelReasoningEffort>,
    ) -> BackendFuture<'_, AgentSessionRuntimeSnapshot>;

    /// Who approves what the session's commands do, and what they can reach:
    /// `/permissions`' two halves, on the Agent that runs the session.
    fn set_permission_mode(
        &self,
        session_id: AgentSessionId,
        mode: hanafubuki_agent::AgentPermissionMode,
    ) -> BackendFuture<'_, ()>;
    fn set_sandbox_mode(
        &self,
        session_id: AgentSessionId,
        mode: hanafubuki_agent::AgentSandboxMode,
    ) -> BackendFuture<'_, ()>;

    /// What `/permissions` reports: the session's own mode, the driven
    /// Agent's configured one, and the sandbox in effect.
    fn permission_modes(
        &self,
        session_id: AgentSessionId,
    ) -> BackendFuture<
        '_,
        hanafubuki_agent_app_server_protocol::payload::SessionPermissionModesResult,
    >;

    /// Approves one retry of an action automatic review denied.
    fn approve_denial(
        &self,
        session_id: AgentSessionId,
        review_id: String,
    ) -> BackendFuture<'_, ()>;

    /// Every plugin row's status: what the interface shows of the Agent's
    /// capabilities, and what `/plugins` turns on and off.
    fn plugin_status(&self) -> BackendFuture<'_, serde_json::Value>;

    /// The Skills the Agent offers, and the ones a session may use.
    fn list_skills(
        &self,
        session_id: Option<AgentSessionId>,
    ) -> BackendFuture<'_, hanafubuki_agent::SkillCatalogSnapshot>;

    /// The MCP servers' status, which the MCP page reports.
    fn mcp_snapshot(
        &self,
        session_id: Option<AgentSessionId>,
    ) -> BackendFuture<'_, hanafubuki_agent::McpApplicationSnapshot>;

    /// The installed packages and the marketplaces they come from, which the
    /// plugin browser lists.
    fn packages(&self) -> BackendFuture<'_, Vec<hanafubuki_agent::AgentPackageStatus>>;

    fn plugin_overview(&self) -> BackendFuture<'_, hanafubuki_agent::AgentPluginOverview>;

    /// One page of the session's transcript.
    fn transcript_page(
        &self,
        request: hanafubuki_agent::AgentTranscriptPageRequest,
    ) -> BackendFuture<'_, hanafubuki_agent::AgentTranscriptPage>;

    /// Forks the session before a turn, so its message can be edited.
    fn edit_from_turn(
        &self,
        session_id: AgentSessionId,
        turn_id: AgentTurnId,
    ) -> BackendFuture<'_, hanafubuki_agent::AgentEditFromTurn>;

    /// Renames the session.
    fn rename_session(
        &self,
        request: hanafubuki_agent::AgentSessionTitleRenameRequest,
    ) -> BackendFuture<'_, hanafubuki_agent::AgentSessionRuntimeSnapshot>;

    /// The person's recent messages.
    fn recent_messages(
        &self,
        maximum: usize,
        after: Option<u128>,
    ) -> BackendFuture<'_, Vec<String>>;

    /// The roots the driven Agent's workspace has.
    fn workspace_roots(
        &self,
        session_id: Option<AgentSessionId>,
    ) -> BackendFuture<'_, Vec<std::path::PathBuf>>;

    /// `session`'s workspace becomes `path`, resolved by the Agent that owns
    /// the session; the roots after the change.
    ///
    /// The two Agents differ here on purpose, and the difference is written
    /// down rather than smoothed over: this machine's is process-wide (one
    /// `/cd` moves every session's root), a peer's is per session — a peer
    /// serves several clients, and one of them changing everyone's
    /// workspace would be a different feature.
    fn set_working_directory(
        &self,
        session_id: AgentSessionId,
        path: std::path::PathBuf,
    ) -> BackendFuture<'_, Vec<std::path::PathBuf>>;

    /// One document of it, and one of its directories.
    fn read_document(
        &self,
        session_id: Option<AgentSessionId>,
        path: std::path::PathBuf,
    ) -> BackendFuture<'_, (std::path::PathBuf, Vec<u8>)>;
    fn resolve_directory(
        &self,
        base: Option<String>,
        path: std::path::PathBuf,
    ) -> BackendFuture<'_, String>;

    fn list_directory(
        &self,
        session_id: Option<AgentSessionId>,
        path: std::path::PathBuf,
    ) -> BackendFuture<'_, hanafubuki_agent_app_server_protocol::FsListResult>;

    /// The directories `path` holds, files left out and no workspace
    /// boundary, so `/cd`'s picker can reach any directory a session could
    /// be moved to. [`Self::list_directory`] stays inside the workspace: a
    /// conversation's documents are not the same question as where it could
    /// work.
    fn list_directories(
        &self,
        path: std::path::PathBuf,
    ) -> BackendFuture<'_, hanafubuki_agent_app_server_protocol::FsListResult>;

    /// A worktree on the driven Agent's machine, and the session bound to it.
    fn worktree_create(
        &self,
        session_id: Option<AgentSessionId>,
    ) -> BackendFuture<'_, hanafubuki_agent::AgentWorktree>;
    fn worktree_bind(
        &self,
        session_id: AgentSessionId,
        path: std::path::PathBuf,
    ) -> BackendFuture<'_, ()>;

    /// The hooks the Agent's files and plugins declare.
    fn hooks_list(&self) -> BackendFuture<'_, hanafubuki_agent::AgentHooks>;

    fn provider_models(
        &self,
        provider_ids: Option<Vec<String>>,
    ) -> BackendFuture<'_, Vec<hanafubuki_agent::AgentProviderModelCatalogResult>>;

    fn forget_model(&self, provider_id: String, model: Option<String>) -> BackendFuture<'_, usize>;

    /// Every Provider the driven Agent has configured, which `/model` lists.
    fn provider_registry(
        &self,
    ) -> BackendFuture<'_, hanafubuki_agent::AgentProviderRegistrySnapshot>;

    /// The roles it offers, which `/role` picks among.
    fn roles(
        &self,
    ) -> BackendFuture<'_, Vec<hanafubuki_agent_app_server_protocol::payload::RoleChoice>>;

    /// A session tree's background work: the sub-agents, the terminals and
    /// the wakes still queued.
    fn background_tasks(
        &self,
        root: AgentSessionId,
    ) -> BackendFuture<'_, hanafubuki_agent::AgentBackgroundTasks>;

    /// Follows a document where it lives, under `watch_id`; a change comes
    /// back as the connection's `fs.changed`.
    fn document_changes(
        &self,
        session: Option<AgentSessionId>,
        path: std::path::PathBuf,
        watch_id: String,
    ) -> BackendFuture<'_, tokio::sync::watch::Receiver<()>>;

    /// Loads the session so it can be read and continued: one the Agent has
    /// not touched since it started is on disk. On a peer this is
    /// `session/resume`, which is also what makes the session this
    /// connection's. `false` when the session came back with no model to run
    /// a turn with, which the interface reports as needing one chosen.
    fn load_session(&self, session_id: AgentSessionId, page_size: usize)
        -> BackendFuture<'_, bool>;

    /// One page of the driven Agent's sessions, which the resume picker
    /// lists.
    fn list_sessions(
        &self,
        request: hanafubuki_agent::AgentSessionListRequest,
    ) -> BackendFuture<'_, hanafubuki_agent::AgentSessionPage>;

    /// The session's events from `after` on, which a journal the interface
    /// follows reads to see what it missed.
    fn events_since(
        &self,
        session_id: AgentSessionId,
        after: Option<hanafubuki_agent::AgentEventSequence>,
    ) -> BackendFuture<'_, hanafubuki_agent::AgentEventBatch>;

    /// The session as the driven Agent has it now, which the status line
    /// reads: a peer's session is as much a session as this machine's.
    fn read_snapshot(
        &self,
        session_id: AgentSessionId,
    ) -> BackendFuture<'_, AgentSessionRuntimeSnapshot>;

    /// What is known of a model: one a session is switching to, named by its
    /// Provider and id, or the one a session runs.
    fn model_metadata(
        &self,
        model: hanafubuki_agent_app_server_protocol::payload::ModelMetadataParams,
    ) -> BackendFuture<'_, hanafubuki_agent::ModelMetadata>;

    /// Grants a plugin the permissions a person chose, and saves its
    /// settings, on the driven Agent.
    fn grant_package_permissions(
        &self,
        id: String,
        permissions: hanafubuki_agent::PackagePermissions,
    ) -> BackendFuture<'_, ()>;
    fn set_package_settings(
        &self,
        id: String,
        settings: serde_json::Value,
    ) -> BackendFuture<'_, ()>;

    /// Archives, restores or deletes the session, and forks it before a
    /// turn, on the driven Agent.
    fn archive_session(&self, session_id: AgentSessionId) -> BackendFuture<'_, ()>;
    fn restore_session(&self, session_id: AgentSessionId) -> BackendFuture<'_, ()>;
    fn delete_session(&self, session_id: AgentSessionId) -> BackendFuture<'_, ()>;
    fn fork_at_head(&self, session_id: AgentSessionId) -> BackendFuture<'_, AgentSessionId>;

    /// What the advisor holds for the session, and its retained outcomes.
    fn advisor_status(
        &self,
        session_id: AgentSessionId,
    ) -> BackendFuture<'_, Option<hanafubuki_agent::AdvisorSessionStatus>>;
    fn advisor_stats(&self) -> BackendFuture<'_, hanafubuki_agent::AdvisorStats>;

    /// The memory store's status, and a session's contribution to it, which
    /// the Memory tab reports and changes.
    fn memory_status(&self) -> BackendFuture<'_, hanafubuki_agent::AgentMemoryStatus>;
    fn memory_contribution(
        &self,
        session_id: AgentSessionId,
    ) -> BackendFuture<'_, hanafubuki_agent_app_server_protocol::payload::MemoryContributionResult>;
    fn set_memory_contribution(
        &self,
        session_id: AgentSessionId,
        revision: u64,
        enabled: bool,
    ) -> BackendFuture<'_, hanafubuki_agent_app_server_protocol::payload::MemoryContributionResult>;
    fn reset_memory(&self, generation: u64) -> BackendFuture<'_, u64>;

    /// The session's goal, if it has one.
    fn goal(
        &self,
        session_id: AgentSessionId,
    ) -> BackendFuture<'_, Option<hanafubuki_agent::AgentGoal>>;

    /// Sets the session's goal, which continues its turn until it is met.
    fn set_goal(
        &self,
        session_id: AgentSessionId,
        objective: String,
        budgets: hanafubuki_agent::AgentGoalBudgets,
    ) -> BackendFuture<'_, hanafubuki_agent::AgentGoal>;

    /// Removes the goal; whether the session had one.
    fn clear_goal(&self, session_id: AgentSessionId) -> BackendFuture<'_, bool>;

    /// Pauses the goal, and resumes it.
    fn pause_goal(
        &self,
        session_id: AgentSessionId,
    ) -> BackendFuture<'_, hanafubuki_agent::AgentGoal>;
    fn resume_goal(
        &self,
        session_id: AgentSessionId,
    ) -> BackendFuture<'_, hanafubuki_agent::AgentGoal>;

    /// Answers an approval the turn asked for.
    fn resolve_approval(
        &self,
        session_id: AgentSessionId,
        turn_id: AgentTurnId,
        generation: AgentGeneration,
        request_id: ApprovalRequestId,
        decision: ApprovalUserDecision,
    ) -> BackendFuture<'_, ()>;

    /// Answers a question the turn put to a person.
    fn resolve_user_input(
        &self,
        session_id: AgentSessionId,
        turn_id: AgentTurnId,
        generation: AgentGeneration,
        request_id: AgentUserInputRequestId,
        answers: Vec<AgentUserInputAnswer>,
    ) -> BackendFuture<'_, ()>;
}
