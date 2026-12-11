//! Actions that a person explicitly invokes through the application.
use crate::{
    AgentSessionId, CancellationToken, PluginFaults, RegistrationError, Registry, RegistryService,
};
pub use hanafubuki_agent_extension_types::{
    ActionArgument, ActionCatalog, ActionDescriptor, ActionId, ActionInput, ActionPlacement,
    ExtensionReport, ReportPage, ReportRow, StatusField, ToolGroupHint,
};
use kardia_macros::Service;
use std::{future::Future, pin::Pin, sync::Arc};

pub struct ActionContext {
    pub session: Option<AgentSessionId>,
    pub argument: ActionArgument,
    pub cancellation: CancellationToken,
}

pub type ActionFuture = Pin<Box<dyn Future<Output = Result<ExtensionReport, String>> + Send>>;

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
    ) -> Result<ExtensionReport, String> {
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
        if !matches!(
            (entry.item().descriptor.input, &context.argument),
            (ActionInput::None, ActionArgument::None)
                | (ActionInput::Text, ActionArgument::Text(_))
        ) {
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
