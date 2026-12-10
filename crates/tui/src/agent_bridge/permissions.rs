// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! `/permissions` and `/approve` onto the facade: the session's permission
//! mode (`set_session_permission_mode`, the configured one when it has
//! none) and sandbox mode (`set_session_sandbox_mode`), and the approval of
//! an action automatic review denied
//! (`approve_denied_action`). The denials are the session's
//! `PermissionReviewCompleted { Denied }` events, as they arrive: the
//! latest ten of each session (Codex's `RecentAutoReviewDenials`).

use std::collections::{HashMap, VecDeque};

use hanafubuki_agent_foundation::agent_settings::{AgentPermissionMode, AgentSandboxMode};
use hanafubuki_agent_session_types::{AgentEventKind, AgentSessionId, PermissionReviewStatus};

use super::{AgentBridge, SessionReply, TurnUpdate};

/// How many of a session's latest denials `/approve` offers, as many as
/// the facade accepts.
const RECENT_DENIALS: usize = 10;

/// An action automatic review denied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DeniedAction {
    pub(crate) review_id: String,
    pub(crate) summary: String,
    /// Why the review denied it, when it said.
    pub(crate) rationale: Option<String>,
}

/// The latest denials of each session, newest first.
#[derive(Debug, Default)]
pub(super) struct RecentDenials(HashMap<AgentSessionId, VecDeque<DeniedAction>>);

impl RecentDenials {
    /// Keeps a denied review of `session_id`'s; other events change nothing.
    pub(super) fn observe(&mut self, session_id: AgentSessionId, kind: &AgentEventKind) {
        let AgentEventKind::PermissionReviewCompleted {
            review_id,
            action_summary,
            status: PermissionReviewStatus::Denied,
            assessment,
            ..
        } = kind
        else {
            return;
        };
        let denials = self.0.entry(session_id).or_default();
        denials.retain(|denial| denial.review_id != *review_id);
        denials.push_front(DeniedAction {
            review_id: review_id.clone(),
            summary: action_summary.clone(),
            rationale: assessment
                .as_ref()
                .map(|assessment| assessment.rationale.clone()),
        });
        denials.truncate(RECENT_DENIALS);
    }

    pub(super) fn of(&self, session_id: AgentSessionId) -> Vec<DeniedAction> {
        self.0
            .get(&session_id)
            .map(|denials| denials.iter().cloned().collect())
            .unwrap_or_default()
    }

    fn remove(&mut self, session_id: AgentSessionId, review_id: &str) {
        if let Some(denials) = self.0.get_mut(&session_id) {
            denials.retain(|denial| denial.review_id != review_id);
        }
    }
}

impl AgentBridge {
    pub(crate) fn windows_setup(&self) -> bool {
        self.backend.windows_setup()
    }

    /// Reads the session's own modes from the Agent that runs it, so the next
    /// session the interface creates keeps them. Only what the session set is
    /// carried: the Agent's configured mode is already the next session's.
    pub(super) fn remember_permissions(&mut self) -> Result<(), String> {
        let Some(id) = self.session_id else {
            // No session to read: nothing is carried, and a preset an earlier
            // session left behind must not be applied to the next one.
            self.pending_permissions = (None, None);
            return Ok(());
        };
        let backend = self.backend.clone();
        let modes = super::workspace::block_on_backend(&self.io, move || async move {
            backend.permission_modes(id).await
        })?;
        let permission = |name: &str| -> Option<AgentPermissionMode> {
            serde_json::from_value(serde_json::Value::String(name.into())).ok()
        };
        let sandbox = |name: &str| -> Option<AgentSandboxMode> {
            serde_json::from_value(serde_json::Value::String(name.into())).ok()
        };
        self.pending_permissions = (
            modes.permission.as_deref().and_then(permission),
            modes.sandbox_override.as_deref().and_then(sandbox),
        );
        Ok(())
    }

    /// Gives the session the modes a preset held where it ran, on the Agent
    /// that runs it now.
    pub(crate) fn set_launch_permission(&mut self, mode: Option<AgentPermissionMode>) {
        self.pending_permissions.0 = mode;
    }
    pub(super) fn apply_pending_permissions(&self, id: AgentSessionId) -> Result<(), String> {
        let (permission, sandbox) = self.pending_permissions;
        if permission.is_none() && sandbox.is_none() {
            return Ok(());
        }
        let backend = self.backend.clone();
        super::workspace::block_on_backend(&self.io, move || async move {
            if let Some(sandbox) = sandbox {
                backend.set_sandbox_mode(id, sandbox).await?;
            }
            if let Some(permission) = permission {
                backend.set_permission_mode(id, permission).await?;
            }
            Ok(())
        })
    }

    /// Sets the session's modes on the Agent that runs it, as the turn's own
    /// task does, so the caller stays off the Agent's runtime.
    fn set_modes(
        &self,
        id: AgentSessionId,
        permission: Option<AgentPermissionMode>,
        sandbox: Option<AgentSandboxMode>,
        reply: SessionReply,
    ) {
        let backend = self.backend.clone();
        self.spawn_session_call("permissions", async move {
            if let Some(sandbox) = sandbox {
                backend
                    .set_sandbox_mode(id, sandbox)
                    .await
                    .map_err(|error| format!("the sandbox mode was not changed: {error}"))?;
            }
            if let Some(permission) = permission {
                backend
                    .set_permission_mode(id, permission)
                    .await
                    .map_err(|error| format!("the permission mode was not changed: {error}"))?;
            }
            Ok(reply)
        });
    }

    /// The session's own mode, the configured one, and the sandbox mode in
    /// effect.
    pub(super) fn permission_modes(&self) -> Result<(), String> {
        let session_id = self.current_id()?;
        let backend = self.backend.clone();
        self.spawn_session_call("permissions", async move {
            let modes = backend.permission_modes(session_id).await?;
            let permission = |name: &str| -> Option<AgentPermissionMode> {
                serde_json::from_value(serde_json::Value::String(name.into())).ok()
            };
            let sandbox = |name: &str| -> Option<AgentSandboxMode> {
                serde_json::from_value(serde_json::Value::String(name.into())).ok()
            };
            Ok(SessionReply::PermissionModes {
                session: modes.permission.as_deref().and_then(permission),
                configured: permission(&modes.configured)
                    .ok_or_else(|| format!("`{}` is not a permission mode", modes.configured))?,
                sandbox: sandbox(&modes.sandbox)
                    .ok_or_else(|| format!("`{}` is not a sandbox mode", modes.sandbox))?,
                windows_setup: modes.windows_setup,
                sandbox_available: modes.sandbox_available,
                sandbox_reason: modes.sandbox_reason,
            })
        });
        Ok(())
    }

    pub(super) fn setup_windows_sandbox(&self) {
        let backend = self.backend.clone();
        self.spawn_session_call("setup-default-sandbox", async move {
            backend
                .settings_action(hanafubuki_agent_client_types::SettingsActionRequest {
                    collection: "sandboxMaintenance".into(),
                    record: Some("system".into()),
                    action: "setup".into(),
                    expected_revision: None,
                    values: Default::default(),
                })
                .await?;
            Ok(SessionReply::WindowsSandboxReady)
        });
    }

    /// A preset: both of the session's modes. The next turn takes them.
    pub(super) fn set_preset(&mut self, mode: AgentPermissionMode, sandbox: AgentSandboxMode) {
        if let Ok(session_id) = self.current_id() {
            self.set_modes(
                session_id,
                Some(mode),
                Some(sandbox),
                SessionReply::PresetSet(mode, sandbox),
            );
        }
    }

    pub(super) fn set_permission_mode(&mut self, mode: AgentPermissionMode) {
        if let Ok(session_id) = self.current_id() {
            self.set_modes(
                session_id,
                Some(mode),
                None,
                SessionReply::PermissionModeSet(mode),
            );
        }
    }

    pub(super) fn denials(&self) -> TurnUpdate {
        let denials = self
            .session_id
            .map(|session_id| self.denials.of(session_id))
            .unwrap_or_default();
        TurnUpdate::Session(SessionReply::Denials(denials))
    }

    /// Approves the denial `review_id`; the facade refuses it while a turn
    /// runs, and says why.
    pub(super) fn approve_denial(&mut self, review_id: String) {
        let Ok(session_id) = self.current_id() else {
            return;
        };
        let Some(summary) = self
            .denials
            .of(session_id)
            .into_iter()
            .find(|denial| denial.review_id == review_id)
            .map(|denial| denial.summary)
        else {
            return;
        };
        let backend = self.backend.clone();
        let denied = review_id.clone();
        self.spawn_session_call("approve", async move {
            backend
                .approve_denial(session_id, denied)
                .await
                .map_err(|error| format!("the action was not approved: {error}"))?;
            Ok(SessionReply::Approved(summary))
        });
        self.denials.remove(session_id, &review_id);
    }
}

#[cfg(test)]
mod tests;
