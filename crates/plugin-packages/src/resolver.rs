//! The loader's resolver: a guest entry's name to its plugin, a kardia-hmr
//! process guest whose metadata comes from the manifest, so resolving it
//! starts nothing, or a WASM guest, whose module is compiled once, on the
//! blocking pool, at its first resolution, with its metadata from the
//! manifest too; and its host-services entry's name to the plugin that
//! provides what the guest may view. Each name keeps one plugin, the stable identity
//! kardia-loader needs across restarts; a new version, install or grant, or
//! a linked package's change, is a new name.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
#[cfg(feature = "wasm")]
use std::time::Duration;

use futures_util::future::BoxFuture;
use futures_util::FutureExt;
use hanafubuki_agent_host::GUEST_LOGGER_PREFIX;
#[cfg(feature = "wasm")]
use hanafubuki_agent_packages::WasmRuntime;
use hanafubuki_agent_packages::{PackageRuntime, ProcessRuntime};
use kardia_core::{Context, Error, PluginDef};
use kardia_hmr::{GuestCommand, GuestMeta, ProcessGuest};
use kardia_loader::{ModuleNotFound, Resolver};
use parking_lot::RwLock;
#[cfg(feature = "wasm")]
use tokio::sync::OnceCell;

use crate::host_services::host_services;
use crate::package::{GuestPackage, GUEST_SERVICE};
use crate::spawn::{GuestSpawner, SpawnContext};
#[cfg(feature = "wasm")]
use crate::wasm::{self, WasmEngines};

/// The longest line a guest may send.
const FRAME_LIMIT: usize = 4 * 1024 * 1024;

#[derive(Clone, Default)]
pub(crate) struct GuestResolver {
    plugins: Arc<RwLock<HashMap<String, Resolved>>>,
    #[cfg(feature = "wasm")]
    engines: WasmEngines,
}

/// An entry name's plugin, or what makes it at the first resolution.
#[derive(Clone)]
enum Resolved {
    Plugin(PluginDef),
    #[cfg(feature = "wasm")]
    Wasm(Arc<WasmLoad>),
}

/// A WASM guest's plugin, made once: compiling its module may take a
/// while, so it is not made while the packages are applied.
#[cfg(feature = "wasm")]
struct WasmLoad {
    package: GuestPackage,
    runtime: WasmRuntime,
    call_timeout: Duration,
    engines: WasmEngines,
    plugin: OnceCell<PluginDef>,
}

impl GuestResolver {
    /// Keeps the plugins of `packages`, each with the revision its entry is
    /// named after, building those it does not have, and drops the rest.
    pub(crate) fn follow(&self, packages: &[(GuestPackage, u64)], context: &Arc<SpawnContext>) {
        let names: HashSet<String> = packages
            .iter()
            .flat_map(|(package, revision)| {
                [
                    package.entry_name(*revision),
                    package.host_entry_name(*revision),
                ]
            })
            .collect();
        #[cfg(feature = "wasm")]
        self.engines.follow(
            packages.iter().map(|(package, _)| package),
            context.call_timeout,
        );
        let mut plugins = self.plugins.write();
        plugins.retain(|name, _| names.contains(name));
        for (package, revision) in packages {
            plugins
                .entry(package.entry_name(*revision))
                .or_insert_with(|| self.guest_plugin(package, context));
            plugins
                .entry(package.host_entry_name(*revision))
                .or_insert_with(|| Resolved::Plugin(host_services(package, context)));
        }
    }

    fn guest_plugin(&self, package: &GuestPackage, context: &Arc<SpawnContext>) -> Resolved {
        match &package.runtime {
            None => {
                Resolved::Plugin(PluginDef::new(|_, _| async { Ok(()) }).name(guest_name(package)))
            }
            Some(PackageRuntime::Process(runtime)) => {
                Resolved::Plugin(process_plugin(package, runtime, context))
            }
            Some(PackageRuntime::Http(_)) => {
                Resolved::Plugin(PluginDef::new(|_, _| async { Ok(()) }).name(guest_name(package)))
            }
            #[cfg(feature = "wasm")]
            Some(PackageRuntime::Wasm(runtime)) => Resolved::Wasm(Arc::new(WasmLoad {
                package: package.clone(),
                runtime: runtime.clone(),
                call_timeout: context.call_timeout,
                engines: self.engines.clone(),
                plugin: OnceCell::new(),
            })),
            #[cfg(not(feature = "wasm"))]
            Some(PackageRuntime::Wasm(_)) => Resolved::Plugin(
                PluginDef::new(|_, _| async {
                    Err(Error::msg(
                        "WebAssembly plugin support (`wasm` feature) is disabled in this build",
                    ))
                })
                .name(guest_name(package)),
            ),
        }
    }
}

impl Resolver for GuestResolver {
    fn resolve(&self, _ctx: &Context, name: &str) -> BoxFuture<'static, Result<PluginDef, Error>> {
        let resolved = self.plugins.read().get(name).cloned();
        let Some(resolved) = resolved else {
            let missing = ModuleNotFound {
                name: name.to_string(),
            };
            return std::future::ready(Err(missing.into())).boxed();
        };
        async move {
            match resolved {
                Resolved::Plugin(plugin) => Ok(plugin),
                #[cfg(feature = "wasm")]
                Resolved::Wasm(load) => Ok(load.plugin().await),
            }
        }
        .boxed()
    }
}

#[cfg(feature = "wasm")]
impl WasmLoad {
    async fn plugin(&self) -> PluginDef {
        self.plugin
            .get_or_init(|| async {
                let (package, runtime) = (self.package.clone(), self.runtime.clone());
                let (call_timeout, engines) = (self.call_timeout, self.engines.clone());
                let made = tokio::task::spawn_blocking(move || {
                    wasm::plugin(&package, &runtime, call_timeout, &engines)
                });
                made.await.unwrap_or_else(|error| {
                    wasm::failing(&self.package, format!("its module was not loaded: {error}"))
                })
            })
            .await
            .clone()
    }
}

/// The package's process guest: its process spawned by [`GuestSpawner`],
/// every export bounded by the call timeout, the plugin named
/// `guest:<id>` (so the Agent's log exporter treats what it logs as the
/// guest's content), declaring the manifest's name and [`GUEST_SERVICE`].
fn process_plugin(
    package: &GuestPackage,
    runtime: &ProcessRuntime,
    context: &Arc<SpawnContext>,
) -> PluginDef {
    let program = runtime.command.first().cloned().unwrap_or_default();
    ProcessGuest::new(GuestCommand::new(program))
        .spawner(GuestSpawner::new(
            package.clone(),
            runtime.clone(),
            context.clone(),
        ))
        .timeout(context.call_timeout)
        .handshake_timeout(context.call_timeout)
        .frame_limit(FRAME_LIMIT)
        .plugin(GuestMeta::new(&package.name).provide(GUEST_SERVICE))
        .name(guest_name(package))
}

/// `guest:<id>`: the Agent's log exporter treats what a plugin of this
/// name logs as the guest's content.
pub(crate) fn guest_name(package: &GuestPackage) -> String {
    format!("{GUEST_LOGGER_PREFIX}{}", package.id.key())
}
