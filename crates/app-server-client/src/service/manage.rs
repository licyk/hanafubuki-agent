//! The calls that read the peer's Agent itself rather than one of its
//! sessions: its plugin rows, Skills, MCP servers, packages, settings, files,
//! worktrees, hooks and review targets.
//!
//! They answer what the peer *is*, which is a different question from what a
//! session of it is doing, and the same connection serves both.

use serde_json::Value;

use crate::connection;
use crate::protocol;

use super::RemoteAgentService;

impl RemoteAgentService {
    /// Every plugin row's status on the peer.
    pub async fn plugins_status(&self) -> Result<Value, String> {
        let (shared, writer) = self.handle()?;
        connection::request(
            &shared,
            &writer,
            protocol::method::METHOD_PLUGINS_STATUS,
            serde_json::json!({}),
            &self.config,
        )
        .await
    }

    /// Every Provider the peer has configured, which `/model` lists.
    pub async fn providers_registry(&self) -> Result<Value, String> {
        let (shared, writer) = self.handle()?;
        connection::request(
            &shared,
            &writer,
            protocol::method::METHOD_PROVIDERS_REGISTRY,
            serde_json::json!({}),
            &self.config,
        )
        .await
    }

    /// What the peer knows of a model, by its Provider and id.
    pub async fn model_metadata(&self, provider_id: &str, model: &str) -> Result<Value, String> {
        let (shared, writer) = self.handle()?;
        let params = serde_json::json!({ "providerId": provider_id, "model": model });
        connection::request(
            &shared,
            &writer,
            protocol::method::METHOD_MODEL_METADATA,
            params,
            &self.config,
        )
        .await
    }

    /// What the peer knows of the model a session runs.
    pub async fn session_model_metadata(&self, session_id: u64) -> Result<Value, String> {
        let (shared, writer) = self.handle()?;
        let params = serde_json::json!({ "sessionId": session_id });
        connection::request(
            &shared,
            &writer,
            protocol::method::METHOD_MODEL_METADATA,
            params,
            &self.config,
        )
        .await
    }

    /// Grants a peer plugin the permissions a person chose.
    pub async fn grant_package_permissions(
        &self,
        id: &str,
        permissions: serde_json::Value,
    ) -> Result<(), String> {
        let (shared, writer) = self.handle()?;
        let params = serde_json::json!({ "id": id, "permissions": permissions });
        connection::request(
            &shared,
            &writer,
            protocol::method::METHOD_PACKAGES_GRANT_PERMISSIONS,
            params,
            &self.config,
        )
        .await
        .map(|_| ())
    }

    /// Saves a peer plugin's settings object.
    pub async fn set_package_settings(
        &self,
        id: &str,
        settings: serde_json::Value,
        preserve_secrets: bool,
    ) -> Result<(), String> {
        let (shared, writer) = self.handle()?;
        let params = serde_json::json!({ "id": id, "settings": settings, "preserveSecrets": preserve_secrets });
        connection::request(
            &shared,
            &writer,
            protocol::method::METHOD_PACKAGES_SET_SETTINGS,
            params,
            &self.config,
        )
        .await
        .map(|_| ())
    }

    /// Runs a review of `target` on the peer, reporting into its session.
    pub async fn review_start(
        &self,
        session_id: u64,
        target: serde_json::Value,
    ) -> Result<Value, String> {
        let (shared, writer) = self.handle()?;
        connection::request(
            &shared,
            &writer,
            protocol::method::METHOD_REVIEW_START,
            serde_json::json!({ "sessionId": session_id, "target": target }),
            &self.config,
        )
        .await
    }

    /// A peer session tree's background work.
    pub async fn background_tasks(&self, root: u64) -> Result<Value, String> {
        let (shared, writer) = self.handle()?;
        connection::request(
            &shared,
            &writer,
            protocol::method::METHOD_BACKGROUND_TASKS,
            serde_json::json!({ "sessionId": root }),
            &self.config,
        )
        .await
    }

    /// What the peer's advisor holds for a session.
    pub async fn advisor_status(&self, session_id: u64) -> Result<Value, String> {
        let (shared, writer) = self.handle()?;
        connection::request(
            &shared,
            &writer,
            protocol::method::METHOD_ADVISOR_STATUS,
            serde_json::json!({ "sessionId": session_id }),
            &self.config,
        )
        .await
    }

    /// The peer's advisor's retained outcomes.
    pub async fn advisor_stats(&self) -> Result<Value, String> {
        let (shared, writer) = self.handle()?;
        connection::request(
            &shared,
            &writer,
            protocol::method::METHOD_ADVISOR_STATS,
            serde_json::json!({}),
            &self.config,
        )
        .await
    }

    /// Follows a document on the peer, under `watch_id`; a change arrives as
    /// `RemoteEvent::FsChanged` with that id.
    pub async fn watch(
        &self,
        session_id: Option<u64>,
        path: &str,
        watch_id: &str,
    ) -> Result<Value, String> {
        let (shared, writer) = self.handle()?;
        let params = serde_json::json!({
            "sessionId": session_id,
            "path": path,
            "watchId": watch_id,
        });
        connection::request(
            &shared,
            &writer,
            protocol::method::METHOD_FS_WATCH,
            params,
            &self.config,
        )
        .await
    }

    /// Stops following it.
    pub async fn unwatch(&self, watch_id: &str) -> Result<(), String> {
        let (shared, writer) = self.handle()?;
        connection::request(
            &shared,
            &writer,
            protocol::method::METHOD_FS_UNWATCH,
            serde_json::json!({ "watchId": watch_id }),
            &self.config,
        )
        .await
        .map(|_| ())
    }

    /// The peer's memory store's status.
    pub async fn memory_status(&self) -> Result<Value, String> {
        let (shared, writer) = self.handle()?;
        connection::request(
            &shared,
            &writer,
            protocol::method::METHOD_MEMORY_STATUS,
            serde_json::json!({}),
            &self.config,
        )
        .await
    }

    /// Whether a peer session contributes to that store, and its revision.
    pub async fn memory_contribution(&self, session_id: u64) -> Result<Value, String> {
        let (shared, writer) = self.handle()?;
        connection::request(
            &shared,
            &writer,
            protocol::method::METHOD_MEMORY_CONTRIBUTION,
            serde_json::json!({ "sessionId": session_id }),
            &self.config,
        )
        .await
    }

    /// Turns it on or off, at the revision read.
    pub async fn set_memory_contribution(
        &self,
        session_id: u64,
        revision: u64,
        enabled: bool,
    ) -> Result<Value, String> {
        let (shared, writer) = self.handle()?;
        connection::request(
            &shared,
            &writer,
            protocol::method::METHOD_MEMORY_SET_CONTRIBUTION,
            serde_json::json!({
                "sessionId": session_id,
                "revision": revision,
                "enabled": enabled,
            }),
            &self.config,
        )
        .await
    }

    /// Wipes the peer's store, at the generation the panel read.
    pub async fn reset_memory(&self, generation: u64) -> Result<Value, String> {
        let (shared, writer) = self.handle()?;
        connection::request(
            &shared,
            &writer,
            protocol::method::METHOD_MEMORY_RESET,
            serde_json::json!({ "generation": generation }),
            &self.config,
        )
        .await
    }

    /// The roles the peer offers, which `/role` picks among.
    pub async fn roles(&self) -> Result<Value, String> {
        let (shared, writer) = self.handle()?;
        connection::request(
            &shared,
            &writer,
            protocol::method::METHOD_ROLES_LIST,
            serde_json::json!({}),
            &self.config,
        )
        .await
    }

    /// The Skills the peer offers, and the ones a session may use.
    pub async fn list_skills(&self, session_id: Option<u64>) -> Result<Value, String> {
        let (shared, writer) = self.handle()?;
        connection::request(
            &shared,
            &writer,
            protocol::method::METHOD_SKILLS_LIST,
            serde_json::json!({ "sessionId": session_id }),
            &self.config,
        )
        .await
    }

    /// The peer's installed packages and its marketplaces.
    pub async fn packages(&self) -> Result<Value, String> {
        let (shared, writer) = self.handle()?;
        connection::request(
            &shared,
            &writer,
            protocol::method::METHOD_PACKAGES_STATUS,
            serde_json::json!({}),
            &self.config,
        )
        .await
    }

    /// The peer's MCP servers' status.
    pub async fn mcp_snapshot(&self) -> Result<Value, String> {
        let (shared, writer) = self.handle()?;
        connection::request(
            &shared,
            &writer,
            protocol::method::METHOD_MCP_SNAPSHOT,
            serde_json::json!({}),
            &self.config,
        )
        .await
    }

    /// The peer's workspace roots, one document of it, and a directory of it.
    pub async fn fs_roots(&self, session_id: Option<u64>) -> Result<Value, String> {
        self.goal_call(
            protocol::method::METHOD_FS_ROOTS,
            serde_json::json!({ "sessionId": session_id }),
        )
        .await
    }

    pub async fn fs_read(
        &self,
        session_id: Option<u64>,
        path: &str,
        max_bytes: Option<u64>,
    ) -> Result<Value, String> {
        self.goal_call(
            protocol::method::METHOD_FS_READ,
            serde_json::json!({
                "sessionId": session_id,
                "path": path,
                "maxBytes": max_bytes,
            }),
        )
        .await
    }

    pub async fn fs_list(&self, session_id: Option<u64>, path: &str) -> Result<Value, String> {
        self.goal_call(
            protocol::method::METHOD_FS_LIST,
            serde_json::json!({ "sessionId": session_id, "path": path }),
        )
        .await
    }

    /// The peer's subdirectories of `path`, with no workspace boundary:
    /// where a session could work, which is what `/cd`'s picker asks.
    pub async fn list_directories(&self, path: &str) -> Result<Value, String> {
        self.goal_call(
            protocol::method::METHOD_FS_LIST_DIRECTORIES,
            serde_json::json!({ "path": path }),
        )
        .await
    }

    /// A worktree the peer makes, and the session it binds to it.
    pub async fn worktree_create(&self, session_id: Option<u64>) -> Result<Value, String> {
        self.goal_call(
            protocol::method::METHOD_WORKTREE_CREATE,
            serde_json::json!({ "sessionId": session_id }),
        )
        .await
    }

    pub async fn worktree_bind(&self, session_id: u64, path: &str) -> Result<(), String> {
        self.goal_call(
            protocol::method::METHOD_WORKTREE_BIND,
            serde_json::json!({ "sessionId": session_id, "path": path }),
        )
        .await
        .map(|_| ())
    }

    /// What `/review` offers on the peer.
    pub async fn review_targets(&self, session_id: u64) -> Result<Value, String> {
        self.goal_call(
            protocol::method::METHOD_REVIEW_TARGETS,
            serde_json::json!({"sessionId": session_id}),
        )
        .await
    }

    /// The hooks the peer's files and plugins declare.
    pub async fn hooks_list(&self) -> Result<Value, String> {
        self.goal_call(protocol::method::METHOD_HOOKS_LIST, serde_json::json!({}))
            .await
    }

    /// Every setting the peer has, its view, a write to it and an action on
    /// it — the settings center's four calls.
    pub async fn settings_catalog(&self) -> Result<Value, String> {
        self.manage_call(
            protocol::method::METHOD_SETTINGS_CATALOG,
            Value::Object(Default::default()),
        )
        .await
    }

    pub async fn settings_view(&self) -> Result<Value, String> {
        self.manage_call(
            protocol::method::METHOD_SETTINGS_VIEW,
            Value::Object(Default::default()),
        )
        .await
    }

    pub async fn settings_write(&self, write: Value) -> Result<Value, String> {
        self.manage_call(protocol::method::METHOD_SETTINGS_WRITE, write)
            .await
    }

    pub async fn settings_action(&self, request: Value) -> Result<Value, String> {
        self.manage_call(protocol::method::METHOD_SETTINGS_ACTION, request)
            .await
    }

    /// One page of a session's transcript, the person's recent messages, a
    /// rename and a backtrack — the history the interface replays.
    pub async fn transcript_page(&self, request: Value) -> Result<Value, String> {
        self.manage_call(protocol::method::METHOD_HISTORY_TRANSCRIPT, request)
            .await
    }

    pub async fn recent_messages(
        &self,
        maximum: usize,
        after: Option<u128>,
    ) -> Result<Value, String> {
        self.manage_call(
            protocol::method::METHOD_HISTORY_RECENT_MESSAGES,
            serde_json::json!({ "maximum": maximum, "after": after, "includeOrigin": true }),
        )
        .await
    }

    pub async fn rename_session(&self, request: Value) -> Result<Value, String> {
        self.manage_call(protocol::method::METHOD_SESSION_RENAME, request)
            .await
    }

    pub async fn edit_from_turn(&self, session_id: u64, turn_id: &str) -> Result<Value, String> {
        self.manage_call(
            protocol::method::METHOD_SESSION_EDIT_FROM_TURN,
            serde_json::json!({ "sessionId": session_id, "turnId": turn_id }),
        )
        .await
    }

    /// One management call: the connection's request with `params`.
    pub(super) async fn manage_call(&self, method: &str, params: Value) -> Result<Value, String> {
        let (shared, writer) = self.handle()?;
        connection::request(&shared, &writer, method, params, &self.config).await
    }
}
