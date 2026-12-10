//! What the host reports about each plugin it runs.

/// Why an Agent plugin cannot be turned off.
pub use hanafubuki_agent_host::ModuleLock as AgentPluginLock;
/// The coarse state of one Agent plugin: a row's state on the generic host.
pub use hanafubuki_agent_host::ModuleState as AgentPluginState;
use hanafubuki_agent_host::ModuleStatus;

use super::AgentPluginDescriptor;

pub use hanafubuki_agent_client_types::{
    AgentPluginContextContribution, AgentPluginContributions, AgentPluginGroup,
    AgentPluginOptionsStatus, AgentPluginStatus,
};

/// The host's status of a row, with its descriptor's summary, what it
/// contributes now and its options.
pub(super) fn plugin_status(
    status: ModuleStatus<AgentPluginGroup>,
    descriptor: Option<&AgentPluginDescriptor>,
    contributions: AgentPluginContributions,
    options: Option<AgentPluginOptionsStatus>,
) -> AgentPluginStatus {
    let ModuleStatus {
        name,
        group,
        state,
        error,
        warning,
        enabled,
        lock,
        restart,
        // The Agent's plugin manager does not show them.
        dependents: _,
    } = status;
    AgentPluginStatus {
        name,
        summary: descriptor
            .map_or("", |descriptor| descriptor.summary)
            .to_string(),
        group,
        state,
        error,
        warning,
        enabled,
        lock,
        restart,
        contributions,
        options,
    }
}
