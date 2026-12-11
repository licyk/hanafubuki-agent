use crate::{ActionId, ExtensionReport};
use hanafubuki_agent_host::{
    FaultPoint, PluginFaults, Register, RegistrationError, Registry, RegistryEntry, RegistryService,
};
use kardia_core::{Context, Inject, PluginDef, Service};
use kardia_macros::Service;
use std::sync::Arc;

pub struct UiContext {
    pub session_id: Option<u64>,
    pub arguments: String,
}

pub enum Intent {
    Builtin(String),
    Report(ExtensionReport),
    Invoke { id: ActionId, text: Option<String> },
}

#[derive(Clone)]
pub struct Command {
    pub name: String,
    pub aliases: Vec<String>,
    pub description: String,
    pub inline_args: bool,
    pub settings_pages: Vec<String>,
    pub execute: Arc<dyn Fn(UiContext) -> Result<Intent, String> + Send + Sync>,
}

#[derive(Clone)]
pub struct CommandHandle(pub(crate) Arc<RegistryEntry<Command>>);

impl CommandHandle {
    pub fn owner(&self) -> &str {
        self.0.owner()
    }
    pub fn spec(&self) -> &Command {
        self.0.item()
    }
    pub fn run(&self, context: UiContext) -> Result<Intent, String> {
        let _lease = self
            .0
            .acquire(&Default::default())
            .ok_or("the UI plugin was unloaded")?;
        self.0
            .guard(FaultPoint::new("UI command"), |command| {
                (command.execute)(context)
            })
            .map_err(|_| format!("UI plugin {} failed", self.owner()))?
    }
}

#[derive(Service)]
#[service(name = "terminal-commands")]
pub struct CommandRegistry(Registry<Command>);
impl CommandRegistry {
    pub(crate) fn new(faults: Arc<PluginFaults>) -> Self {
        Self(Registry::with_faults(faults))
    }
}
impl RegistryService for CommandRegistry {
    type Item = Command;
    fn registry(&self) -> &Registry<Command> {
        &self.0
    }
    fn admit(existing: &[&Command], item: &Command) -> Result<(), RegistrationError> {
        for name in std::iter::once(&item.name).chain(&item.aliases) {
            if existing
                .iter()
                .any(|registered| &registered.name == name || registered.aliases.contains(name))
            {
                return Err(RegistrationError::Duplicate {
                    registry: "terminal commands",
                    identity: name.clone(),
                });
            }
        }
        Ok(())
    }
}

pub const BUILTIN_OWNER: &str = "terminal-builtin";

pub fn ui_plugin(owner: &str, mut commands: Vec<Command>) -> PluginDef {
    if owner != BUILTIN_OWNER {
        for command in &mut commands {
            command.name = format!("{owner}:{}", command.name);
            for alias in &mut command.aliases {
                *alias = format!("{owner}:{alias}");
            }
        }
    }
    let commands = Arc::new(commands);
    PluginDef::new(move |ctx: Context, _| {
        let commands = commands.clone();
        async move {
            let registry = ctx.get::<CommandRegistry>()?;
            for command in commands.iter() {
                registry.register(command.clone())?;
            }
            Ok(())
        }
    })
    .name(owner)
    .inject(Inject::new().with(CommandRegistry::NAME))
}
