//! Dynamic contribution hub connecting v2 HTTP/WS extensions (`PUT /v1/contributions`)
//! to the Agent kernel's registries (tools, context, prompts, hooks, user actions,
//! and live WS event observation).

mod context;
mod hooks;
mod tools;

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use hanafubuki_agent_contracts::extensions::{ContributionSnapshot, UserActionRegistry};
use hanafubuki_agent_contracts::{
    CancellationToken, ContextRegistry, ContextRendererRegistry, ObserverRegistry,
    PromptContributorRegistry, Register, ToolSourceRegistry,
};
use hanafubuki_agent_host::GUEST_LOGGER_PREFIX;
use kardia_core::{Context, Fiber, Inject, PluginDef, Service};
use parking_lot::{Mutex, RwLock};
use serde_json::Value;

use crate::host_bridge::{ContributionSink, HostBridgeServer};
use crate::http_runtime::{ExtensionClient, ExtensionSupervisor};

const CANCEL_POLL: Duration = Duration::from_millis(50);

pub(crate) struct DynamicHub {
    supervisor: Arc<ExtensionSupervisor>,
    call_timeout: Duration,
    snapshots: RwLock<BTreeMap<String, ContributionSnapshot>>,
    parent_ctx: Mutex<Option<Context>>,
    owner_fibers: Mutex<BTreeMap<String, Fiber>>,
}

impl DynamicHub {
    pub(crate) fn new(supervisor: Arc<ExtensionSupervisor>, call_timeout: Duration) -> Arc<Self> {
        Arc::new(Self {
            supervisor,
            call_timeout,
            snapshots: RwLock::new(BTreeMap::new()),
            parent_ctx: Mutex::new(None),
            owner_fibers: Mutex::new(BTreeMap::new()),
        })
    }

    pub(crate) fn mount(
        self: &Arc<Self>,
        ctx: &Context,
        bridge: Arc<HostBridgeServer>,
    ) -> Result<(), String> {
        *self.parent_ctx.lock() = Some(ctx.clone());
        ctx.get::<ToolSourceRegistry>()
            .map_err(|e| e.to_string())?
            .register(Arc::new(tools::DynamicToolSource::new(Arc::clone(self))))
            .map_err(|e| e.to_string())?;
        ctx.get::<PromptContributorRegistry>()
            .map_err(|e| e.to_string())?
            .register(Arc::new(context::DynamicPrompts::new(Arc::clone(self))))
            .map_err(|e| e.to_string())?;
        hooks::register(ctx, Arc::clone(self))?;
        ctx.get::<ObserverRegistry>()
            .map_err(|e| e.to_string())?
            .register(Arc::new(context::DynamicEventObserver::new(bridge)))
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    pub(crate) fn unmount(&self) {
        *self.parent_ctx.lock() = None;
        self.snapshots.write().clear();
        let fibers: Vec<Fiber> = std::mem::take(&mut *self.owner_fibers.lock())
            .into_values()
            .collect();
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            for fiber in fibers {
                handle.spawn(async move {
                    let _ = fiber.dispose().await;
                });
            }
        }
    }

    pub(crate) fn withdraw_owner(&self, owner: &str) {
        self.snapshots.write().remove(owner);
        if let Some(fiber) = self.owner_fibers.lock().remove(owner) {
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                handle.spawn(async move {
                    let _ = fiber.dispose().await;
                });
            }
        }
    }

    pub(super) fn active_snapshots(&self) -> Vec<(String, ContributionSnapshot)> {
        let guard = self.snapshots.read();
        guard
            .iter()
            .filter(|(owner, _)| self.supervisor.is_running(owner))
            .map(|(owner, snap)| (owner.clone(), snap.clone()))
            .collect()
    }

    pub(super) fn client(&self, owner: &str) -> Option<ExtensionClient> {
        self.supervisor.client(owner)
    }

    pub(super) fn call_timeout(&self) -> Duration {
        self.call_timeout
    }

    async fn apply_owner_contributions(
        self: &Arc<Self>,
        owner: &str,
        snapshot: ContributionSnapshot,
    ) -> Result<(), String> {
        let parent = self
            .parent_ctx
            .lock()
            .clone()
            .ok_or_else(|| "dynamic contribution hub is not mounted".to_string())?;
        let actions = snapshot.actions.clone();
        let sections = snapshot.context_sections.clone();
        let prompt_slot = snapshot
            .prompt
            .as_ref()
            .map(|p| p.slot.clone().unwrap_or_else(|| "capabilities".to_string()));
        self.snapshots.write().insert(owner.to_string(), snapshot);

        let previous = self.owner_fibers.lock().remove(owner);
        if let Some(old) = previous {
            let _ = old.dispose().await;
        }

        if actions.is_empty() && sections.is_empty() && prompt_slot.is_none() {
            self.supervisor.set_issues(owner, Vec::new());
            return Ok(());
        }

        let owner_key = owner.to_string();
        let hub = Arc::clone(self);
        let plugin_name = format!("{GUEST_LOGGER_PREFIX}{owner}");
        let def = PluginDef::new(move |ctx: Context, _| {
            let owner_key = owner_key.clone();
            let hub = Arc::clone(&hub);
            let actions = actions.clone();
            let sections = sections.clone();
            let prompt_slot = prompt_slot.clone();
            async move {
                let mut issues = Vec::new();
                context::register_owner_contributions(
                    &ctx,
                    &owner_key,
                    &hub,
                    &actions,
                    &sections,
                    prompt_slot.as_deref(),
                    &mut issues,
                );
                hub.supervisor.set_issues(&owner_key, issues);
                Ok(())
            }
        })
        .name(plugin_name)
        .inject(
            Inject::new()
                .with(UserActionRegistry::NAME)
                .with(ContextRegistry::NAME)
                .with(ContextRendererRegistry::NAME),
        );

        let fiber = parent.plugin_def(&def, Value::Null).map_err(|error| {
            format!("failed to mount dynamic contributions for {owner}: {error}")
        })?;
        let _ = fiber.settled().await;
        self.owner_fibers.lock().insert(owner.to_string(), fiber);
        Ok(())
    }
}

pub(crate) struct HubContributionSink(pub(crate) Arc<DynamicHub>);

impl ContributionSink for HubContributionSink {
    fn apply<'a>(
        &'a self,
        owner: &'a str,
        snapshot: ContributionSnapshot,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), String>> + Send + 'a>> {
        let hub = Arc::clone(&self.0);
        let owner = owner.to_string();
        Box::pin(async move { hub.apply_owner_contributions(&owner, snapshot).await })
    }
}

pub(super) async fn wait_cancelled(cancellation: &CancellationToken) {
    while !cancellation.is_cancelled() {
        tokio::time::sleep(CANCEL_POLL).await;
    }
}
