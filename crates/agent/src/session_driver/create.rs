//! Main sessions created by the host and by approved thread operations.
use super::*;
use crate::session_workspace::session_workspace;
use crate::{AgentModelInfo, ResolvedAgentProvider};
use hanafubuki_agent_kernel::{
    AgentSessionConfig, AgentSessionHeadForkOutcome, AgentSessionHeadForkRequest,
};

impl AgentSessionDriver {
    /// Start an independent main session with the receiver's own defaults.
    pub(crate) fn create_main(
        &self,
        roots: crate::AgentWorkspaceRoots,
    ) -> Result<AgentSessionId, String> {
        let registry = self.config.providers()?;
        let provider_id = registry
            .default_provider_id
            .as_deref()
            .ok_or("No default Agent Provider is configured")?;
        let resolved = crate::service::resolve_settings_provider(&registry, provider_id)?;
        let workspace = self.bind_workspace(roots)?;
        self.discovery.request(Some(provider_id));
        self.create_session_with_provider(
            AgentSessionMode::Default,
            self.config.settings()?,
            resolved,
            crate::roles::AgentSessionRole::default(),
            Some(workspace),
            None,
        )
        .map(|s| s.id)
    }

    pub(crate) fn create_session_with_provider(
        &self,
        mode: AgentSessionMode,
        settings: hanafubuki_agent_config::AgentSettings,
        resolved: ResolvedAgentProvider,
        role: crate::roles::AgentSessionRole,
        workspace: Option<hanafubuki_agent_kernel::AgentSessionWorkspace>,
        instructions_override: Option<String>,
    ) -> Result<AgentSessionRuntimeSnapshot, String> {
        let mut policy = resolved.policy;
        if let Some(model) = role.model {
            policy.model = model;
        }
        if role.reasoning_effort.is_some() {
            policy.reasoning_effort = role.reasoning_effort;
        }
        let provider = resolved.definition;
        let model_configured = !policy.model.is_empty();
        let instructions = if model_configured {
            AgentModelInfo::from_provider(
                policy.model.clone(),
                provider.protocol,
                &self.base_instructions,
                self.base_instructions_configured,
            )
            .resolve_instructions(None)
        } else {
            Default::default()
        };
        let protocol = model_api_protocol(provider.protocol);
        let context_window_tokens = settings
            .compaction
            .context_window_tokens
            .or(policy.context_window_tokens);
        let configured_facts = if model_configured {
            configured_model_facts(&provider, context_window_tokens, &policy.model)
        } else {
            Default::default()
        };
        let auto_compact_threshold_percent = settings
            .compaction
            .threshold_percent
            .or(policy.auto_compact_threshold_percent);
        let compaction_capability = policy.compaction_capability;
        let turn_budget = policy.turn_budget;
        let config = AgentSessionConfig {
            provider_id: provider.id.clone(),
            provider_protocol: protocol,
            model: policy.model,
            instructions_override,
            instructions,
            mode,
            reasoning_effort: if model_configured {
                policy.reasoning_effort
            } else {
                None
            },
            // The kernel resolves the window, the configured one first.
            // The kernel resolves the token ratio too, the configured one
            // first.
            context_window_tokens: None,
            bytes_per_token_millis: None,
            input_capabilities: policy.input_capabilities,
            auto_compaction_enabled: policy.auto_compaction_enabled,
            auto_compact_threshold_percent,
            compaction_capability: if model_configured {
                compaction_capability
            } else {
                hanafubuki_agent_kernel::ModelCompactionCapability::LocalSummary
            },
            sampling_retry_policy: hanafubuki_agent_kernel::AgentSamplingRetryPolicy::default(),
            // The kernel resolves the window and sets its source.
            context_window_source: None,
            compaction_strategy: session_compaction_strategy(&settings.compaction, false, false),
            scope: role.scope,
            role_instructions: role.instructions,
            configured_facts,
        };
        warn_unreachable_background_threshold(
            config.compaction_strategy,
            &settings.compaction,
            config.auto_compact_threshold_percent,
        );
        let workspace = workspace.unwrap_or_else(|| {
            self.workspace
                .roots()
                .map(|roots| session_workspace(roots.primary()))
                .unwrap_or_default()
        });
        let snapshot = if model_configured {
            self.core.create_model_session(
                config,
                protocol,
                crate::service::model_address(&provider),
                resolved.credential,
                resolved.headers,
                hanafubuki_agent_kernel::ModelRetryPolicy::default(),
                compaction_capability,
                workspace,
            )
        } else {
            self.core.create_unconfigured_session(config, workspace)
        }
        .map_err(|error| error.to_string())?;
        self.core
            .set_session_turn_budget_policy(snapshot.id, turn_budget)
            .map_err(|error| error.to_string())?;
        self.core
            .initialize_session_memory_contribution(
                snapshot.id,
                snapshot.memory_contribution.revision,
                settings.memory.enabled && settings.memory.generate_memories,
            )
            .map_err(|error| error.to_string())?;
        self.core
            .snapshot(snapshot.id)
            .map_err(|error| error.to_string())
    }

    pub(crate) fn fork_session_at_head(
        &self,
        request: AgentSessionHeadForkRequest,
    ) -> Result<AgentSessionHeadForkOutcome, String> {
        self.core
            .activate_session(request.source_session_id)
            .map_err(|error| error.to_string())?;
        let settings = self.config.settings()?;
        let mut outcome = self
            .core
            .fork_session_at_head(request)
            .map_err(|error| error.to_string())?;
        self.core
            .initialize_session_memory_contribution(
                outcome.session.id,
                outcome.session.memory_contribution.revision,
                settings.memory.enabled && settings.memory.generate_memories,
            )
            .map_err(|error| error.to_string())?;
        outcome.session = self
            .core
            .snapshot(outcome.session.id)
            .map_err(|error| error.to_string())?;
        Ok(outcome)
    }
}
