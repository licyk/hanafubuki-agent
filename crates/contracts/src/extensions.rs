//! Actions and live status widgets that human-facing extensions contribute.
use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use kardia_macros::Service;
use parking_lot::RwLock;
use tokio::sync::watch;

use crate::{
    AgentSessionId, CancellationToken, PluginFaults, RegistrationError, Registry, RegistryService,
};
pub use hanafubuki_agent_extension_types::{
    ActionArgument, ActionCatalog, ActionContinuation, ActionDescriptor, ActionId, ActionInput,
    ActionOutcome, ActionPlacement, BadgeItem, ContributionSnapshot, DynamicActionSpec,
    DynamicContextSectionSpec, DynamicHooksSpec, DynamicPromptSpec, DynamicToolEffect,
    DynamicToolExecution, DynamicToolRisk, DynamicToolSpec, ExtensionReport, FormField,
    FormFieldKind, NotifyLevel, ReportPage, ReportRow, SelectOption, StatusField, StatusTone,
    StatusWidget, StatusWidgetCatalog, ToolDisplayHint, ToolGroupHint, ViewBlock, ViewPage,
};

pub struct ActionContext {
    pub session: Option<AgentSessionId>,
    pub argument: ActionArgument,
    pub continuation: Option<ActionContinuation>,
    pub cancellation: CancellationToken,
}

pub type ActionFuture = Pin<Box<dyn Future<Output = Result<ActionOutcome, String>> + Send>>;

pub struct UserAction {
    pub descriptor: ActionDescriptor,
    pub invoke: Arc<dyn Fn(ActionContext) -> ActionFuture + Send + Sync>,
}

#[derive(Service, Default)]
#[service(name = "agent-user-actions")]
pub struct UserActionRegistry(Registry<UserAction>);

impl UserActionRegistry {
    pub fn with_faults(faults: Arc<PluginFaults>) -> Self {
        Self(Registry::with_faults(faults))
    }

    pub fn catalog(&self) -> ActionCatalog {
        let snapshot = self.0.snapshot();
        let mut actions: Vec<_> = snapshot
            .items()
            .map(|action| action.descriptor.clone())
            .collect();
        actions.sort_by(|left, right| left.id.cmp(&right.id));
        ActionCatalog {
            revision: snapshot.revision(),
            actions,
        }
    }

    pub async fn invoke(
        &self,
        revision: u64,
        id: &ActionId,
        context: ActionContext,
    ) -> Result<ActionOutcome, String> {
        let snapshot = self.0.snapshot();
        if revision != snapshot.revision() {
            return Err("the extension catalog changed; refresh the catalog".into());
        }
        let entry = snapshot
            .entries()
            .iter()
            .find(|entry| &entry.item().descriptor.id == id)
            .ok_or_else(|| format!("unknown action {}:{}", id.owner, id.local_id))?;
        let _lease = entry
            .acquire(&context.cancellation)
            .ok_or("the action was unloaded")?;
        if context.continuation.is_none()
            && !matches!(
                (entry.item().descriptor.input, &context.argument),
                (ActionInput::None, ActionArgument::None)
                    | (ActionInput::Text, ActionArgument::Text(_))
            )
        {
            return Err("the action argument does not match its declaration".into());
        }
        entry
            .guard_async(crate::ExtensionPoint::UserAction, |action| {
                (action.invoke)(context)
            })
            .await
            .map_err(|_| format!("action {}:{} panicked", id.owner, id.local_id))?
    }
}

impl RegistryService for UserActionRegistry {
    type Item = UserAction;
    fn registry(&self) -> &Registry<UserAction> {
        &self.0
    }
    fn check_owner(owner: &str, action: &UserAction) -> Result<(), RegistrationError> {
        let owner = owner
            .strip_prefix(hanafubuki_agent_host::GUEST_LOGGER_PREFIX)
            .unwrap_or(owner);
        if owner != action.descriptor.id.owner {
            return Err(RegistrationError::Rejected {
                registry: "user actions",
                reason: format!("the action belongs to a different owner than {owner}"),
            });
        }
        Ok(())
    }
    fn admit(existing: &[&UserAction], item: &UserAction) -> Result<(), RegistrationError> {
        let id = &item.descriptor.id;
        if existing.iter().any(|action| &action.descriptor.id == id) {
            return Err(RegistrationError::Duplicate {
                registry: "user actions",
                identity: format!("{}:{}", id.owner, id.local_id),
            });
        }
        Ok(())
    }
}

/// Live status bar items pushed by installed extensions over Host Bridge.
#[derive(Service)]
#[service(name = "agent-status-widgets")]
pub struct StatusWidgetRegistry {
    widgets: RwLock<BTreeMap<(String, String), StatusWidget>>,
    revision: watch::Sender<u64>,
}

impl Default for StatusWidgetRegistry {
    fn default() -> Self {
        let (revision, _) = watch::channel(0);
        Self {
            widgets: RwLock::new(BTreeMap::new()),
            revision,
        }
    }
}

impl StatusWidgetRegistry {
    pub fn catalog(&self) -> StatusWidgetCatalog {
        let widgets = self.widgets.read().values().cloned().collect();
        StatusWidgetCatalog {
            revision: *self.revision.borrow(),
            widgets,
        }
    }

    pub fn subscribe(&self) -> watch::Receiver<u64> {
        self.revision.subscribe()
    }

    pub fn upsert(&self, mut widget: StatusWidget) {
        let key = (widget.owner.clone(), widget.id.clone());
        widget.text = widget.text.trim().to_string();
        let changed = {
            let mut guard = self.widgets.write();
            if guard.get(&key) == Some(&widget) {
                false
            } else {
                guard.insert(key, widget);
                true
            }
        };
        if changed {
            self.revision
                .send_modify(|rev| *rev = rev.saturating_add(1));
        }
    }

    pub fn remove(&self, owner: &str, id: &str) {
        let removed = self
            .widgets
            .write()
            .remove(&(owner.to_string(), id.to_string()))
            .is_some();
        if removed {
            self.revision
                .send_modify(|rev| *rev = rev.saturating_add(1));
        }
    }

    pub fn clear_owner(&self, owner: &str) {
        let mut guard = self.widgets.write();
        let before = guard.len();
        guard.retain(|(entry_owner, _), _| entry_owner != owner);
        let changed = guard.len() != before;
        drop(guard);
        if changed {
            self.revision
                .send_modify(|rev| *rev = rev.saturating_add(1));
        }
    }
}
