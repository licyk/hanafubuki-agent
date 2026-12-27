//! The shared preparation of regular and woken child turns.

use std::sync::Arc;

use hanafubuki_agent_config::SettingValue;
use hanafubuki_agent_contracts::{TurnExtensions, UserCommandTimeout};
use hanafubuki_agent_kernel::{
    AgentError, AgentEventSink, AgentPermissionMode, AgentSessionId, AgentTurnInput,
    AgentTurnOrigin, AgentTurnOutcome, AgentWakePolicy,
};
use hanafubuki_agent_plugin_execution::DEFAULT_USER_COMMAND_TIMEOUT_MINUTES;

use super::{admission_cancellation, hierarchical_compression, AgentSessionDriver};
use hanafubuki_agent_contracts::{TurnAdmissionRequest, TurnWake};
use hanafubuki_agent_foundation::blocking::run_blocking_operation;
use hanafubuki_agent_kernel::{AgentBackgroundCompactionThreshold, AgentSessionMode};

impl AgentSessionDriver {
    /// The turn's extensions: what the turn admission contributors plugins
    /// registered return (the `skills` plugin freezes the turn's Skill
    /// catalog), the sandbox its commands run in, the threshold of
    /// `[compaction.background]` and the tuning of
    /// `[compaction.hierarchical]`.
    pub(crate) async fn collect_turn_extensions(
        &self,
        session_id: AgentSessionId,
        mode: AgentSessionMode,
    ) -> Result<TurnExtensions, AgentError> {
        let settings = self.read_settings().await?;
        let background = AgentBackgroundCompactionThreshold {
            percent: settings.compaction.background.threshold_percent,
        };
        let hierarchical = hierarchical_compression(&settings.compaction.hierarchical);
        let user_command_timeout_minutes = settings
            .plugin_options
            .resolve("execution", &crate::host::execution_option_schema())
            .value("userCommandTimeoutMinutes")
            .and_then(|value| match value {
                SettingValue::Integer(minutes) => u64::try_from(*minutes).ok(),
                _ => None,
            })
            .unwrap_or(DEFAULT_USER_COMMAND_TIMEOUT_MINUTES);
        let sandbox = self.sandbox_settings(session_id, settings)?;
        let workspace = hanafubuki_agent_contracts::TurnWorkspace {
            roots: self.workspace_roots_async(session_id).await?.into_vec(),
        };
        let mut turn = hanafubuki_agent_kernel::collect_turn_extensions(
            &self.registries.turn_admission,
            &TurnAdmissionRequest {
                session_id,
                mode,
                workspace: Some(workspace.clone()),
            },
            &self.core.session_scope(session_id)?,
            &admission_cancellation(),
            self.core.limits().plugin_call_deadline,
        )
        .await?;
        if mode == AgentSessionMode::Plan {
            let config = self.config.clone();
            let effort = run_blocking_operation(
                self.blocking.as_ref(),
                "read plan reasoning effort",
                move || {
                    config
                        .providers()
                        .map(|registry| registry.model_policy.plan_reasoning_effort)
                },
            )
            .await
            .map_err(AgentError::Persistence)?
            .map_err(AgentError::Persistence)?;
            if let Some(effort) = effort {
                turn.insert(Arc::new(hanafubuki_agent_contracts::PlanReasoningEffort(
                    effort,
                )));
            }
        }
        turn.insert(Arc::new(workspace));
        turn.insert(Arc::new(sandbox));
        turn.insert(Arc::new(background));
        turn.insert(Arc::new(hierarchical));
        turn.insert(Arc::new(UserCommandTimeout(
            std::time::Duration::from_secs(user_command_timeout_minutes.saturating_mul(60)),
        )));
        let on = mode != AgentSessionMode::Plan
            && self.core.snapshot(session_id)?.wake_policy == AgentWakePolicy::On;
        turn.insert(Arc::new(TurnWake { on }));
        Ok(turn)
    }

    pub(crate) async fn run_turn(
        &self,
        session_id: AgentSessionId,
        input: crate::AgentTurnInput,
        event_sink: Arc<dyn AgentEventSink>,
    ) -> Result<AgentTurnOutcome, AgentError> {
        let mut prepared = self
            .prepare_turn(session_id, Some(input.text), input.permission_mode)
            .await?;
        prepared.images = input.images;
        prepared.skills = input.skills;
        self.core
            .start_turn_with_sink(session_id, prepared, event_sink)
            .await
    }

    pub(crate) async fn run_wake_turn(
        &self,
        session_id: AgentSessionId,
        event_sink: Arc<dyn AgentEventSink>,
    ) -> Result<Option<AgentTurnOutcome>, AgentError> {
        let input = self.prepare_turn(session_id, None, None).await?;
        if self.core.snapshot(session_id)?.wake_policy == AgentWakePolicy::Off {
            return Ok(None);
        }
        self.core
            .start_wake_turn_with_sink(session_id, input, event_sink)
            .await
    }

    pub(crate) async fn prepare_turn(
        &self,
        session_id: AgentSessionId,
        message: Option<String>,
        permission_mode: Option<AgentPermissionMode>,
    ) -> Result<AgentTurnInput, AgentError> {
        let session = self
            .activate_provider_session(session_id)
            .await
            .map_err(AgentError::InvalidInput)?;
        let permission_mode = self
            .turn_permission_mode(session_id, permission_mode)
            .await
            .map_err(AgentError::InvalidInput)?;
        let world_state = self
            .collect_world_state(
                session_id,
                session.mode,
                permission_mode,
                message.clone(),
                TurnExtensions::default(),
            )
            .await?;
        let turn = self
            .collect_turn_extensions(session_id, session.mode)
            .await?;
        Ok(AgentTurnInput {
            text: message.unwrap_or_default(),
            images: Vec::new(),
            skills: Vec::new(),
            permission_mode,
            turn,
            world_state,
            origin: AgentTurnOrigin::Programmatic,
            provisional_title: None,
        })
    }
}
