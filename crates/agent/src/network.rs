//! The network settings the host owns and the Agent's HTTP clients follow.

/// The proxy the Agent's web tools, MCP servers and OAuth reach the network
/// through; the standalone Agent's `[network]` section holds it.
pub use hanafubuki_agent_config::AgentProxy;

/// Where the host's network settings come from. Read when the Agent starts
/// and again whenever the host says its settings changed
/// (`AgentSlot::apply_saved_settings`); it must not block.
pub trait NetworkSettingsPort: Send + Sync {
    /// The proxy as the host's settings say now, or why they cannot say.
    fn proxy(&self) -> Result<AgentProxy, String>;
    #[doc(hidden)]
    fn http_proxy(&self) -> Result<HttpProxy, String> {
        self.proxy().map(Into::into)
    }
}

use hanafubuki_agent_foundation::proxy::HttpProxy;
use hanafubuki_agent_process::{executor::ExecutorManager, system_proxy::SystemProxy};
use parking_lot::{Mutex, RwLock};
use std::sync::Arc;

#[derive(Default)]
pub(crate) struct EmbeddedNetwork(pub(crate) RwLock<AgentProxy>);

impl NetworkSettingsPort for EmbeddedNetwork {
    fn proxy(&self) -> Result<AgentProxy, String> {
        Ok(self.0.read().clone())
    }
}

pub(crate) struct AppliedNetwork {
    source: Arc<dyn NetworkSettingsPort>,
    executor: ExecutorManager,
    refresh_gate: Mutex<()>,
    system: RwLock<HttpProxy>,
}

impl AppliedNetwork {
    pub(crate) fn new(
        source: Arc<dyn NetworkSettingsPort>,
        executor: ExecutorManager,
    ) -> Result<Arc<Self>, String> {
        let network = Arc::new(Self {
            source,
            executor,
            refresh_gate: Default::default(),
            system: Default::default(),
        });
        network.refresh()?;
        Ok(network)
    }

    /// Called on the construction/settings worker; port reads only use the snapshot.
    pub(crate) fn refresh(&self) -> Result<(), String> {
        let _refresh = self.refresh_gate.lock();
        let proxy = self.source.proxy()?;
        let detected = if proxy == AgentProxy::System {
            SystemProxy::detect(&self.executor)
        } else {
            SystemProxy::default()
        };
        let routes = &detected.desktop;
        let defaults = [
            ("HTTP_PROXY", routes.http.clone()),
            ("HTTPS_PROXY", routes.https.clone()),
            ("ALL_PROXY", routes.all.clone()),
            (
                "NO_PROXY",
                (!routes.bypass.is_empty()).then(|| routes.bypass.clone()),
            ),
        ]
        .into_iter()
        .filter(|(_, v)| v.is_some())
        .map(|(k, v)| (k.into(), v))
        .collect();
        self.executor
            .child_environment()
            .set_proxy_environment(defaults, crate::standalone::proxy_environment(&proxy));
        *self.system.write() = detected.http;
        Ok(())
    }
}

impl NetworkSettingsPort for AppliedNetwork {
    fn proxy(&self) -> Result<AgentProxy, String> {
        self.source.proxy()
    }
    fn http_proxy(&self) -> Result<HttpProxy, String> {
        match self.source.proxy()? {
            AgentProxy::System => Ok(self.system.read().clone()),
            other => Ok(other.into()),
        }
    }
}

/// Resolve an Agent-owned HTTP client outside a running service, such as the CLI updater.
pub fn resolve_http_proxy(proxy: AgentProxy) -> HttpProxy {
    match proxy {
        AgentProxy::System => SystemProxy::detect(&ExecutorManager::default()).http,
        proxy => proxy.into(),
    }
}
