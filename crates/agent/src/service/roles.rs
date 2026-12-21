//! The role catalog of the instance (site/content/docs/roles.en.mdx), and
//! the roles sessions are given.

use std::sync::Arc;

use hanafubuki_agent_kernel::{AgentError, AgentSessionId, AgentSessionRuntimeSnapshot};

use super::AgentApplicationService;
use crate::roles::{AgentRoleCatalog, AgentSessionRole, DEFAULT_ROLE};
use crate::{AgentSessionModelSelectionRequest, AgentSessionReasoningEffortRequest};

impl AgentApplicationService {
    /// The roles as the last settings or package publication left them,
    /// the installed plugins' that are on included: read when the Agent is
    /// built and again by every [`Self::reload_packages`], which each
    /// settings write runs. A session
    /// takes its role from it when it is created or its role is set.
    pub fn roles(&self) -> Arc<AgentRoleCatalog> {
        self.roles.current()
    }

    /// Gives `session_id` the role `role` of the current catalog: its scope
    /// and instructions, then its model and reasoning effort, if it sets
    /// them, through the model selection. `default` clears the scope. Only
    /// while no turn runs in the session; the scope is committed durably
    /// before the model is selected. Returns the session's snapshot.
    pub async fn set_session_role(
        &self,
        session_id: AgentSessionId,
        role: &str,
    ) -> Result<AgentSessionRuntimeSnapshot, String> {
        let role = self
            .session_role(Some(role))
            .map_err(|error| error.to_string())?;
        let service = self.clone();
        let (scope, instructions) = (role.scope, role.instructions);
        let mut snapshot = hanafubuki_agent_foundation::blocking::run_blocking_operation(
            self.blocking.as_ref(),
            "agent session role worker",
            move || {
                service.core.activate_session(session_id)?;
                service
                    .core
                    .set_session_role(session_id, scope, instructions)
            },
        )
        .await?
        .map_err(|error| error.to_string())?;
        if let Some(model) = role.model.filter(|model| *model != snapshot.model) {
            snapshot = self
                .set_session_model(AgentSessionModelSelectionRequest {
                    session_id,
                    generation: snapshot.generation,
                    revision: snapshot.revision,
                    provider_id: snapshot.provider_id.clone(),
                    model,
                })
                .await?;
        }
        if let Some(effort) = role.reasoning_effort {
            snapshot = self
                .set_session_reasoning_effort(AgentSessionReasoningEffortRequest {
                    session_id,
                    generation: snapshot.generation,
                    revision: snapshot.revision,
                    effort: Some(effort),
                })
                .await?;
        }
        Ok(snapshot)
    }

    /// What a session takes of the role `name` (`default` without one). A
    /// role no source defines, or that is not usable, is invalid input
    /// naming the usable ones.
    pub(super) fn session_role(&self, name: Option<&str>) -> Result<AgentSessionRole, AgentError> {
        let name = name.unwrap_or(DEFAULT_ROLE);
        let catalog = self.roles();
        let Some(role) = catalog.session_role(name) else {
            let usable = catalog
                .roles()
                .map(|role| role.name.as_str())
                .collect::<Vec<_>>()
                .join(", ");
            let why = match catalog.unusable_role(name) {
                Some(unusable) => format!("the role `{name}` is not usable: {}", unusable.reason),
                None => format!("no role is named `{name}`"),
            };
            return Err(AgentError::InvalidInput(format!(
                "{why}; the usable roles are {usable}"
            )));
        };
        Ok(role)
    }

    /// After `disabledTools` changed: the catalog is read again, and every
    /// loaded session that holds a role takes the scope the role now
    /// resolves to. A session whose turn or compaction runs keeps its scope
    /// until its role is set again; a session in the history store alone
    /// takes it when it is resumed.
    pub(crate) async fn refresh_session_scopes(&self) {
        self.roles
            .rebuild(&self.config, || self.packages.loaded().roles());
        let catalog = self.roles();
        let scopes: Vec<_> = self
            .session_snapshots()
            .into_iter()
            .filter_map(|snapshot| {
                let name = snapshot
                    .role
                    .clone()
                    .unwrap_or_else(|| DEFAULT_ROLE.to_string());
                catalog
                    .session_role(&name)
                    .map(|role| (snapshot.id, role.scope))
            })
            .collect();
        let service = self.clone();
        let _ = hanafubuki_agent_foundation::blocking::run_blocking_operation(
            self.blocking.as_ref(),
            "agent session scope refresh worker",
            move || {
                for (session_id, scope) in scopes {
                    if let Err(error) = service.core.refresh_session_scope(session_id, scope) {
                        log::debug!("session {session_id} keeps its scope: {error}");
                    }
                }
            },
        )
        .await;
    }
}
