use crate::{CommandHandle, CommandRegistry, PluginDef};
use hanafubuki_agent_host::{
    HostProfile, ModuleGroup, ModuleHost, ModuleHostOptions, ModuleRow, PluginFaults,
    RegistryService, RootServices,
};
use parking_lot::RwLock;
use std::{collections::BTreeSet, sync::Arc, time::Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Group {
    Core,
    Optional,
}
impl ModuleGroup for Group {
    fn is_core(self) -> bool {
        self == Self::Core
    }
}

struct Profile {
    commands: Arc<CommandRegistry>,
    disabled: Arc<RwLock<BTreeSet<String>>>,
}
impl HostProfile for Profile {
    type Group = Group;
    type Settings = BTreeSet<String>;
    const NOUN: &'static str = "UI plugin";
    const HOST: &'static str = "the terminal";
    const SHUTDOWN_WORKER: &'static str = "terminal-plugins";
    fn settings(&self) -> Option<Self::Settings> {
        Some(self.disabled.read().clone())
    }
    fn disables(settings: &Self::Settings, name: &str) -> bool {
        settings.contains(name)
    }
    fn modules_changed(&self) {}
    fn host_task_panicked(&self, message: &str) {
        log::error!("terminal plugin host: {message}");
    }
    fn provide_root(&self, root: &RootServices<'_>) -> Result<(), String> {
        root.provide(self.commands.clone())
    }
}

pub struct UiHost {
    host: Arc<ModuleHost<Profile>>,
    disabled: Arc<RwLock<BTreeSet<String>>>,
    commands: Arc<CommandRegistry>,
}
impl UiHost {
    pub async fn start(
        builtin: PluginDef,
        plugins: Vec<PluginDef>,
        safe_mode: bool,
    ) -> Result<Self, String> {
        let faults = Arc::new(PluginFaults::default());
        let commands = Arc::new(CommandRegistry::new(faults.clone()));
        let disabled = Arc::default();
        let profile = Profile {
            commands: commands.clone(),
            disabled: Arc::clone(&disabled),
        };
        let rows = std::iter::once(ModuleRow::unconfigured(Group::Core, builtin))
            .chain(
                plugins
                    .into_iter()
                    .map(|p| ModuleRow::unconfigured(Group::Optional, p)),
            )
            .collect();
        let host = Arc::new(ModuleHost::new(
            profile,
            faults,
            rows,
            ModuleHostOptions {
                safe_mode,
                ..Default::default()
            },
        )?);
        host.ensure_started().await;
        Ok(Self {
            host,
            disabled,
            commands,
        })
    }
    pub fn subscribe(&self) -> tokio::sync::watch::Receiver<u64> {
        self.commands.registry().subscribe()
    }
    pub fn commands(&self) -> Vec<CommandHandle> {
        self.commands
            .registry()
            .snapshot()
            .entries()
            .iter()
            .cloned()
            .map(CommandHandle)
            .collect()
    }
    pub async fn set_enabled(&self, owner: &str, enabled: bool) -> Result<(), String> {
        self.host.check_enablement(owner, enabled)?;
        if enabled {
            self.disabled.write().remove(owner);
        } else {
            self.disabled.write().insert(owner.into());
        }
        for (_, settle) in self.host.reconfigure() {
            settle.await.map_err(|e| e.to_string())?;
        }
        Ok(())
    }
    pub async fn shutdown(&self, deadline: Instant) -> Result<(), String> {
        let issues = self.host.shutdown(deadline).await;
        if issues.is_empty() {
            Ok(())
        } else {
            Err(issues
                .into_iter()
                .map(|issue| issue.message)
                .collect::<Vec<_>>()
                .join(", "))
        }
    }
}
