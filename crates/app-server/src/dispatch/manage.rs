//! What a client reads of the Agent rather than of a session: its plugin rows,
//! the Skills they offer, the MCP servers, the installed packages, and the
//! goal a session works toward.

use super::*;
use hanafubuki_agent_app_server_protocol::payload::{
    FsChangedNotification, FsUnwatchParams, FsWatchParams, FsWatchResult, MemoryContributionParams,
    MemoryContributionResult, MemoryResetParams, MemoryResetResult, ModelMetadataParams,
    PackageGrantParams, PackageSettingsParams, ReviewStartParams, RoleChoice,
};

impl AppServer {
    pub(super) fn maintenance(
        &self,
        id: hanafubuki_agent_app_server_protocol::RequestId,
        params: Option<Value>,
    ) -> Result<(), RpcError> {
        let p: hanafubuki_agent_app_server_protocol::maintenance::MaintenanceParams =
            decode(params)?;
        let host = self
            .maintenance
            .clone()
            .ok_or_else(|| RpcError::internal("the serving host manages its own installation"))?;
        self.spawn_work(id, async move {
            let report = tokio::task::spawn_blocking(move || host(p.action))
                .await
                .map_err(|e| RpcError::internal(e.to_string()))?
                .map_err(RpcError::internal)?;
            to_value(report)
        })
    }

    pub(super) fn workspace_diff(
        &self,
        id: hanafubuki_agent_app_server_protocol::RequestId,
        params: Option<Value>,
    ) -> Result<(), RpcError> {
        let params: FsRootsParams = decode(params)?;
        let session = params.session_id.map(|id| self.known(id)).transpose()?;
        let agent = self.agent.clone();
        self.spawn_work(id, async move {
            to_value(
                agent
                    .display_diff(session)
                    .await
                    .map_err(|e| RpcError::internal(e.to_string()))?,
            )
        })
    }

    /// A worktree for the session, on **this** machine's file system — which
    /// is the peer's when this server is a peer.
    pub(super) async fn worktree_create(
        &mut self,
        params: Option<Value>,
    ) -> Result<Value, RpcError> {
        let params: WorktreeCreateParams = decode(params)?;
        let owner = match params.session_id {
            Some(session_id) => Some(self.known(session_id)?),
            None => None,
        };
        let source = params
            .source_session_id
            .map(|id| self.known(id))
            .transpose()?
            .or(owner);
        let worktree = self
            .agent
            .worktree_create_from(source, owner)
            .await
            .map_err(|error| RpcError::internal(error.to_string()))?;
        to_value(worktree)
    }

    /// Binds the session to a worktree on **this** machine.
    pub(super) async fn worktree_availability(
        &self,
        params: Option<Value>,
    ) -> Result<Value, RpcError> {
        let params: FsRootsParams = decode(params)?;
        let session = params.session_id.map(|id| self.known(id)).transpose()?;
        to_value(
            self.agent
                .worktree_unavailability(session)
                .await
                .map_err(|e| RpcError::internal(e.to_string()))?,
        )
    }

    pub(super) async fn worktree_list(&self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: FsRootsParams = decode(params)?;
        let worktrees = match params.session_id {
            Some(id) => self.agent.worktree_list_for_session(self.known(id)?).await,
            None => self.agent.worktree_list().await,
        };
        to_value(worktrees.map_err(|e| RpcError::internal(e.to_string()))?)
    }

    pub(super) async fn worktree_remove(&self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: hanafubuki_agent_app_server_protocol::payload::WorktreeRemoveParams =
            decode(params)?;
        let path = std::path::PathBuf::from(params.path);
        match params.session_id {
            Some(id) => {
                self.agent
                    .worktree_remove_for_session(self.known(id)?, path)
                    .await
            }
            None => self.agent.worktree_remove(path).await,
        }
        .map_err(|e| RpcError::internal(e.to_string()))?;
        Ok(Value::Null)
    }

    pub(super) async fn worktree_bind(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: WorktreeBindParams = decode(params)?;
        let session_id = self.known(params.session_id)?;
        self.agent
            .worktree_bind(std::path::PathBuf::from(params.path), session_id)
            .await
            .map_err(|error| RpcError::internal(error.to_string()))?;
        Ok(Value::Object(serde_json::Map::new()))
    }

    pub(super) async fn review_targets(&self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: SessionIdParams = decode(params)?;
        let session = self.known(params.session_id)?;
        let targets = self
            .agent
            .review_targets_for_session(session)
            .await
            .map_err(|error| RpcError::internal(error.to_string()))?;
        to_value(targets)
    }

    pub(super) async fn hooks_list(&mut self) -> Result<Value, RpcError> {
        let hooks = self
            .agent
            .hooks_list()
            .await
            .map_err(|error| RpcError::internal(error.to_string()))?;
        to_value(hooks)
    }

    pub(super) async fn goal_get(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: SessionIdParams = decode(params)?;
        let session_id = self.known(params.session_id)?;
        let goal = self
            .agent
            .goal(session_id)
            .await
            .map_err(|error| RpcError::internal(error.to_string()))?;
        to_value(goal)
    }

    /// Sets the session's goal, which continues its turn until it is met.
    pub(super) async fn goal_set(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: GoalSetParams = decode(params)?;
        let session_id = self.known(params.session_id)?;
        let budgets: hanafubuki_agent::AgentGoalBudgets = match params.budgets {
            Some(budgets) => serde_json::from_value(budgets)
                .map_err(|error| RpcError::invalid_params("budgets", error.to_string()))?,
            None => Default::default(),
        };
        let goal = self
            .agent
            .set_goal(session_id, params.objective, budgets)
            .await
            .map_err(|error| RpcError::internal(error.to_string()))?;
        to_value(goal)
    }

    pub(super) async fn goal_clear(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: SessionIdParams = decode(params)?;
        let session_id = self.known(params.session_id)?;
        let had = self
            .agent
            .clear_goal(session_id)
            .await
            .map_err(|error| RpcError::internal(error.to_string()))?;
        to_value(had)
    }

    pub(super) async fn goal_pause(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: SessionIdParams = decode(params)?;
        let session_id = self.known(params.session_id)?;
        let goal = self
            .agent
            .pause_goal(session_id)
            .await
            .map_err(|error| RpcError::internal(error.to_string()))?;
        to_value(goal)
    }

    pub(super) async fn goal_resume(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: SessionIdParams = decode(params)?;
        let session_id = self.known(params.session_id)?;
        let goal = self
            .agent
            .resume_goal(session_id)
            .await
            .map_err(|error| RpcError::internal(error.to_string()))?;
        to_value(goal)
    }

    /// Every plugin row's status: what `/plugins` and the settings center
    /// read, and what turning a row on or off goes through.
    pub(super) fn plugins_status(&mut self) -> Result<Value, RpcError> {
        to_value(self.agent.plugin_status())
    }

    /// The Skills the Agent offers, and — with a session — the ones it may
    /// use.
    pub(super) fn skills_list(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: SessionListSkillsParams = decode(params)?;
        let catalog = match params.session_id {
            Some(session_id) => {
                let session_id = self.known(session_id)?;
                self.agent.list_skills_for_session(session_id)
            }
            None => self.agent.list_skills(),
        }
        .map_err(|error| RpcError::internal(error.to_string()))?;
        to_value(catalog)
    }

    /// The MCP servers' status, which the interface's MCP page shows.
    pub(super) async fn mcp_snapshot(&mut self) -> Result<Value, RpcError> {
        let snapshot = self
            .agent
            .mcp_snapshot()
            .await
            .map_err(|error| RpcError::internal(error.to_string()))?;
        to_value(snapshot)
    }

    /// The installed packages and the marketplaces they come from.
    pub(super) async fn packages_status(&mut self) -> Result<Value, RpcError> {
        to_value(
            self.agent
                .plugin_overview()
                .await
                .map_err(RpcError::internal)?,
        )
    }
    /// The roots the workspace has, which the interface lists documents from.
    /// `fs/list-directories`: the subdirectories of one directory, with no
    /// workspace boundary. It answers where a session could work, which is
    /// what `/cd`'s picker needs; `fs/list` stays inside the workspace,
    /// because that is what a conversation's documents are.
    pub(super) fn fs_list_directories(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: FsListDirectoriesParams = decode(params)?;
        let entries = self
            .agent
            .list_directories(std::path::Path::new(&params.path))
            .map_err(|error| RpcError::invalid_params("path", error))?;
        to_value(FsListResult {
            entries: entries
                .into_iter()
                .map(|entry| FsEntry {
                    name: entry
                        .path
                        .file_name()
                        .map(|name| name.to_string_lossy().to_string())
                        .unwrap_or_default(),
                    path: entry.path.to_string_lossy().to_string(),
                    directory: entry.directory,
                })
                .collect(),
        })
    }

    pub(super) fn fs_roots(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: FsRootsParams = decode(params)?;
        let roots = match params.session_id {
            Some(session_id) => {
                let session_id = self.known(session_id)?;
                self.agent
                    .session_workspace_roots(session_id)
                    .map_err(RpcError::internal)?
            }
            None => self.agent.workspace_roots().map_err(RpcError::internal)?,
        };
        to_value(FsRootsResult {
            roots: roots
                .roots()
                .iter()
                .map(|root| root.to_string_lossy().to_string())
                .collect(),
        })
    }

    /// One document of **this** machine's workspace — the peer's, when this
    /// server is a peer.
    pub(super) fn fs_read(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: FsReadParams = decode(params)?;
        let session = match params.session_id {
            Some(session_id) => Some(self.known(session_id)?),
            None => None,
        };
        let max_bytes = params
            .max_bytes
            .map_or(hanafubuki_agent::MAXIMUM_SOURCE_IMAGE_BYTES, |bytes| {
                usize::try_from(bytes).unwrap_or(hanafubuki_agent::MAXIMUM_SOURCE_IMAGE_BYTES)
            });
        let document = self
            .agent
            .read_workspace_document(session, std::path::Path::new(&params.path), max_bytes)
            .map_err(RpcError::internal)?;
        to_value(FsReadResult {
            path: document.path.to_string_lossy().to_string(),
            bytes_base64: base64::Engine::encode(
                &base64::engine::general_purpose::STANDARD,
                &document.bytes,
            ),
        })
    }

    /// One directory of **this** machine's workspace.
    pub(super) fn fs_list(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: FsListParams = decode(params)?;
        let session = match params.session_id {
            Some(session_id) => Some(self.known(session_id)?),
            None => None,
        };
        let entries = self
            .agent
            .browse_workspace_directory(session, std::path::Path::new(&params.path))
            .map_err(RpcError::internal)?;
        to_value(FsListResult {
            entries: entries
                .into_iter()
                .map(|entry| FsEntry {
                    name: entry
                        .path
                        .file_name()
                        .map(|name| name.to_string_lossy().to_string())
                        .unwrap_or_default(),
                    path: entry.path.to_string_lossy().to_string(),
                    directory: entry.directory,
                })
                .collect(),
        })
    }
    /// Every Provider the peer has configured, which `/model` lists.
    pub(super) async fn providers_registry(&mut self) -> Result<Value, RpcError> {
        let registry = self
            .agent
            .provider_registry_snapshot()
            .await
            .map_err(RpcError::internal)?;
        use hanafubuki_agent_app_server_protocol::settings::{ProviderRegistryView, ProviderView};
        to_value(ProviderRegistryView {
            revision: registry.revision,
            default_provider_id: registry.default_provider_id,
            model_policy: registry.model_policy,
            providers: registry
                .providers
                .into_iter()
                .map(|p| ProviderView {
                    id: p.id,
                    display_name: p.display_name,
                    enabled: p.enabled,
                    protocol: p.protocol,
                    base_url: p.base_url,
                    token_configured: p.api_token.is_some(),
                    request_header_names: p.request_headers.into_iter().map(|h| h.name).collect(),
                    models: p.models,
                })
                .collect(),
        })
    }

    /// The roles the peer offers, which `/role` picks among.
    pub(super) fn roles(&mut self) -> Result<Value, RpcError> {
        let catalog = self.agent.roles();
        let roles: Vec<RoleChoice> = catalog
            .roles()
            .map(|role| RoleChoice {
                name: role.name.clone(),
                description: role.description.clone(),
            })
            .collect();
        to_value(roles)
    }

    /// What is known of a model, by its Provider and id or by the session
    /// that runs it.
    pub(super) async fn model_metadata(
        &mut self,
        params: Option<Value>,
    ) -> Result<Value, RpcError> {
        let params: ModelMetadataParams = decode(params)?;
        let metadata = match (params.session_id, params.provider_id, params.model) {
            (Some(session_id), _, _) => {
                let session_id = self.known(session_id)?;
                self.agent
                    .session_model_metadata(session_id)
                    .map_err(|error| RpcError::internal(error.to_string()))?
            }
            (None, Some(provider_id), Some(model)) => self
                .agent
                .model_metadata(&provider_id, &model)
                .await
                .map_err(RpcError::internal)?,
            _ => {
                return Err(RpcError::invalid_params(
                    "sessionId",
                    "a model is named by a session, or by its Provider and id".to_string(),
                ))
            }
        };
        to_value(metadata)
    }

    /// Grants a plugin the permissions a person chose.
    pub(super) async fn packages_grant(
        &mut self,
        params: Option<Value>,
    ) -> Result<Value, RpcError> {
        let params: PackageGrantParams = decode(params)?;
        let permissions = serde_json::from_value(params.permissions).map_err(|error| {
            RpcError::invalid_params(
                "permissions",
                format!("the permissions are not ones: {error}"),
            )
        })?;
        self.agent
            .grant_package_permissions(&params.id, permissions)
            .await
            .map_err(RpcError::internal)?;
        Ok(Value::Object(serde_json::Map::new()))
    }

    /// Saves a plugin's settings object.
    pub(super) async fn packages_settings(
        &mut self,
        params: Option<Value>,
    ) -> Result<Value, RpcError> {
        let params: PackageSettingsParams = decode(params)?;
        self.agent
            .set_package_settings(&params.id, params.settings)
            .await
            .map_err(RpcError::internal)?;
        Ok(Value::Object(serde_json::Map::new()))
    }

    /// Runs a review of what the target names, reporting into the session.
    pub(super) fn review_start(
        &self,
        id: hanafubuki_agent_app_server_protocol::RequestId,
        params: Option<Value>,
    ) -> Result<(), RpcError> {
        use hanafubuki_agent_app_server_protocol::payload::ReviewOutcome;
        let params: ReviewStartParams = decode(params)?;
        let session_id = self.known(params.session_id)?;
        let target = serde_json::from_value(params.target).map_err(|error| {
            RpcError::invalid_params("target", format!("the target is not one: {error}"))
        })?;
        let agent = self.agent.clone();
        self.spawn_work(id, async move {
            let result = match agent.start_review(session_id, target).await {
                Ok(output) => ReviewOutcome::Finished(output),
                Err(hanafubuki_agent::AgentError::Cancelled) => ReviewOutcome::Cancelled,
                Err(hanafubuki_agent::AgentError::FeatureUnavailable { reason, .. }) => {
                    ReviewOutcome::Unavailable(reason)
                }
                Err(error) => return Err(RpcError::internal(error.to_string())),
            };
            to_value(result)
        })
    }

    pub(super) fn review_cancel(
        &self,
        id: hanafubuki_agent_app_server_protocol::RequestId,
        params: Option<Value>,
    ) -> Result<(), RpcError> {
        let params: SessionIdParams = decode(params)?;
        let session = self.known(params.session_id)?;
        let agent = self.agent.clone();
        self.spawn_work(id, async move {
            agent
                .cancel_session_review(session)
                .await
                .map_err(|error| RpcError::internal(error.to_string()))?;
            Ok(Value::Null)
        })
    }

    /// A session tree's background work: the sub-agents, the terminals and
    /// the wakes still queued, which `/subagents` and `/tasks` list.
    pub(super) async fn background_tasks(
        &mut self,
        params: Option<Value>,
    ) -> Result<Value, RpcError> {
        let params: SessionIdParams = decode(params)?;
        let root = self.known(params.session_id)?;
        let tasks = self
            .agent
            .background_tasks(root)
            .await
            .map_err(|error| RpcError::internal(error.to_string()))?;
        to_value(tasks)
    }

    /// What the advisor holds for a session, which `/status` and the status
    /// line report.
    pub(super) fn advisor_status(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: SessionIdParams = decode(params)?;
        let session_id = self.known(params.session_id)?;
        to_value(self.agent.advisor_session_status(session_id))
    }

    /// The advisor's retained outcomes, which `/advisor stats` writes out.
    pub(super) async fn advisor_stats(&mut self) -> Result<Value, RpcError> {
        let stats = self
            .agent
            .advisor_stats()
            .await
            .map_err(|error| RpcError::internal(error.to_string()))?;
        to_value(stats)
    }

    /// The memory store's status, which the Memory tab reports.
    pub(super) fn memory_status(&mut self) -> Result<Value, RpcError> {
        to_value(self.agent.memory_status().map_err(RpcError::internal)?)
    }

    /// Whether the session contributes to the store, and its revision.
    pub(super) fn memory_contribution(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: SessionIdParams = decode(params)?;
        let session_id = self.known(params.session_id)?;
        let (mode, revision) = self
            .agent
            .memory_session_contribution(session_id)
            .map_err(RpcError::internal)?;
        to_value(MemoryContributionResult {
            mode: mode_name(mode),
            revision,
        })
    }

    /// Turns the session's contribution on or off, at the revision read.
    pub(super) fn memory_set_contribution(
        &mut self,
        params: Option<Value>,
    ) -> Result<Value, RpcError> {
        let params: MemoryContributionParams = decode(params)?;
        let session_id = self.known(params.session_id)?;
        let (mode, revision) = self
            .agent
            .set_memory_session_contribution(session_id, params.revision, params.enabled)
            .map_err(RpcError::internal)?;
        to_value(MemoryContributionResult {
            mode: mode_name(mode),
            revision,
        })
    }

    /// Wipes the store, at the generation the panel read.
    pub(super) fn memory_reset(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: MemoryResetParams = decode(params)?;
        let generation = self
            .agent
            .reset_memory(params.generation)
            .map_err(RpcError::internal)?;
        to_value(MemoryResetResult { generation })
    }

    /// Every setting the peer has, which its settings center shows.
    pub(super) async fn settings_catalog(&mut self) -> Result<Value, RpcError> {
        let catalog = self
            .agent
            .settings_catalog()
            .await
            .map_err(RpcError::internal)?;
        to_value(catalog)
    }

    /// The peer's settings as they resolve.
    pub(super) async fn settings_view(&mut self) -> Result<Value, RpcError> {
        let view = self
            .agent
            .settings_view()
            .await
            .map_err(RpcError::internal)?;
        let s = view.settings;
        to_value(
            hanafubuki_agent_app_server_protocol::settings::ClientSettings {
                permission_mode: s.permission_mode,
                memory_enabled: s.memory.enabled,
                models_dev: s.model_metadata.models_dev,
            },
        )
    }

    /// Writes settings **on the peer**, which is what the interface's write
    /// does when it drives one.
    pub(super) async fn settings_write(
        &mut self,
        params: Option<Value>,
    ) -> Result<Value, RpcError> {
        let write: hanafubuki_agent::SettingsWrite = decode(params)?;
        let outcome = self
            .agent
            .write_setting_values(write)
            .await
            .map_err(RpcError::internal)?;
        to_value(outcome)
    }

    /// Runs a settings action **on the peer**.
    pub(super) async fn settings_action(
        &mut self,
        params: Option<Value>,
    ) -> Result<Value, RpcError> {
        let request: hanafubuki_agent::SettingsActionRequest = decode(params)?;
        let outcome = self
            .agent
            .run_settings_action(request)
            .await
            .map_err(RpcError::internal)?;
        to_value(outcome)
    }
}

/// A contribution mode's name, as its own type writes it.
fn mode_name(mode: hanafubuki_agent::AgentMemoryContributionMode) -> String {
    serde_json::to_value(mode)
        .ok()
        .and_then(|value| value.as_str().map(str::to_string))
        .unwrap_or_default()
}

impl AppServer {
    /// Follows a document for this connection: a change is reported as
    /// `fs.changed` under the id the client gave, so the client never has to
    /// correlate a watch it did not name.
    pub(super) fn fs_watch(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: FsWatchParams = decode(params)?;
        let session = match params.session_id {
            Some(session_id) => Some(self.known(session_id)?),
            None => None,
        };
        let watch_id = params.watch_id.clone();
        let outbound = self.outbound.clone();
        let announced = watch_id.clone();
        let watch = self
            .agent
            .watch_workspace_document(session, std::path::Path::new(&params.path), move || {
                let Some(outbound) = &outbound else {
                    return;
                };
                if let Ok(params) = serde_json::to_value(FsChangedNotification {
                    watch_id: announced.clone(),
                    changed_paths: Vec::new(),
                }) {
                    let _ =
                        outbound.send(Frame::notification(method::METHOD_FS_CHANGED, Some(params)));
                }
            })
            .map_err(RpcError::internal)?;
        // Held for as long as the connection is: dropping it stops the
        // operating system's subscription.
        self.watches.insert(watch_id, watch);
        to_value(FsWatchResult { path: params.path })
    }

    /// Stops following a document.
    pub(super) fn fs_unwatch(&mut self, params: Option<Value>) -> Result<Value, RpcError> {
        let params: FsUnwatchParams = decode(params)?;
        self.watches.remove(&params.watch_id);
        Ok(Value::Object(serde_json::Map::new()))
    }
}
