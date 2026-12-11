use crate::network::{AgentProxy, EmbeddedNetwork, NetworkSettingsPort};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use hanafubuki_agent_foundation::background_worker::WorkerShutdownDiagnostic;
use hanafubuki_agent_foundation::environment::ChildProcessEnvironment;
use hanafubuki_agent_process::executor::ExecutorManager;

use super::{
    shutdown_agent, spawn_agent_start, AgentLaunch, AgentLauncher, AgentSlot, AgentStartMarker,
    AgentStatus, AGENT_START_SETTLE,
};
use crate::skill_watcher::SkillCatalogWatcher;

/// The Agent beside the desktop application: its slot, its crash-loop
/// marker and the environment of its processes.
/// Composition holds it next to `DesktopApplication`, which runs without it,
/// and starts it once the application is presented. The Agent's processes
/// are its own: its Executor, built at the start, is not the host's.
#[derive(Clone)]
pub struct DesktopAgent {
    network: Arc<EmbeddedNetwork>,
    slot: AgentSlot,
    marker: AgentStartMarker,
    child_environment: ChildProcessEnvironment,
}

impl DesktopAgent {
    /// An Agent whose slot [`Self::start`] fills, whose processes inherit
    /// `inherited_environment` in place of this process's environment, as
    /// the host's own do.
    pub fn new(
        slot: AgentSlot,
        marker: AgentStartMarker,
        inherited_environment: HashMap<String, Option<String>>,
    ) -> Self {
        let child_environment =
            ChildProcessEnvironment::with_inherited_overlay(inherited_environment);
        Self {
            network: Arc::default(),
            slot,
            marker,
            child_environment,
        }
    }

    /// Install this port in `AgentHostPorts.network` to use this instance's setter.
    pub fn network_port(&self) -> Arc<dyn NetworkSettingsPort> {
        self.network.clone()
    }

    /// Accept a proxy before start or for subsequent requests and children.
    /// Running services apply the change asynchronously. The host owns persistence.
    ///
    /// ```
    /// use hanafubuki_agent::{AgentHostPorts, AgentProxy, DesktopAgent};
    ///
    /// fn configure(agent: &DesktopAgent, ports: &mut AgentHostPorts) -> Result<(), String> {
    ///     ports.network = agent.network_port();
    ///     agent.set_proxy(AgentProxy::Explicit("http://localhost:7890".into()))?;
    ///     // The same setter also applies changes after start.
    ///     agent.set_proxy(AgentProxy::Disabled)?;
    ///     agent.set_proxy(AgentProxy::System)
    /// }
    /// ```
    pub fn set_proxy(&self, proxy: AgentProxy) -> Result<(), String> {
        let proxy = match proxy {
            AgentProxy::Explicit(address) => AgentProxy::manual(address)?,
            other => other,
        };
        *self.network.0.write() = proxy;
        self.slot.apply_saved_settings();
        Ok(())
    }

    /// Replaces the overlay applied last to every process the Agent starts
    /// from now on (the host's proxy), as the host does for its own.
    pub fn replace_child_environment(&self, entries: HashMap<String, Option<String>>) {
        self.child_environment.replace(entries);
    }

    /// The overlay itself, for a host port that keeps it current.
    pub(crate) fn child_environment(&self) -> ChildProcessEnvironment {
        self.child_environment.clone()
    }

    #[cfg(test)]
    pub(crate) fn child_environment_for_test(&self) -> HashMap<String, Option<String>> {
        self.child_environment.snapshot()
    }

    /// The slot itself, for a holder that resolves the Agent per call.
    pub fn slot(&self) -> &AgentSlot {
        &self.slot
    }

    pub fn status(&self) -> AgentStatus {
        self.slot.status()
    }

    /// Hands the slot `launch`, which builds every Agent instance of the
    /// run, with the Agent's own Executor and Skill watcher, and starts the
    /// first (a slot that is off starts it when it is turned on); the
    /// watcher follows each instance that runs. Returns at once: the Agent instance gets its own runtime and the start
    /// runs there — construction and recovery on its blocking pool, the
    /// plugins as its tasks, the MCP servers in the background. A failure
    /// leaves the slot `Failed`.
    pub fn start(&self, launch: AgentLaunch) {
        spawn_agent_start(
            self.slot.clone(),
            AgentLauncher::new(
                launch,
                ExecutorManager::new(self.child_environment.clone()),
                SkillCatalogWatcher::idle(),
                self.marker.clone(),
                AGENT_START_SETTLE,
            ),
        );
    }

    /// Shuts the Agent down within `budget` (`AGENT_SHUTDOWN_BUDGET`): stops
    /// the Skill watcher, cancels a start under way, stops a running Agent's
    /// stages in order and sweeps its processes, then stops its runtime. Clears this run's start attempt: an orderly
    /// exit is not a crash. Blocks the caller, which is outside any async
    /// context.
    pub fn shutdown(&self, budget: Duration) -> Vec<WorkerShutdownDiagnostic> {
        shutdown_agent(&self.slot, &self.marker, budget)
    }
}
