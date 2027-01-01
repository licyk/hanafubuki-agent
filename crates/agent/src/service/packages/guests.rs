//! The installed plugins as one instance opens them: the store and its
//! content, the hooks engine, and the Agent methods their guests may call.

use std::sync::Arc;

use hanafubuki_agent_config::AgentConfig;
use hanafubuki_agent_foundation::background_worker::BackgroundWorkerGroup;
use hanafubuki_agent_foundation::blocking::BlockingOperationPort;
use hanafubuki_agent_hooks::HooksEngine;
use hanafubuki_agent_process::executor::ExecutorManager;
use hanafubuki_agent_workspace_fs::WorkspaceFsService;

use super::AgentMcpApplication;
use crate::packages::{guest_host, AgentHostBridge, AgentPackages, GuestActions, GuestReach};
use crate::skills::AgentSkillApplication;
use crate::{AgentStoragePaths, WorkspaceRootsPort};

/// What the guest host is built from, beside the packages themselves.
pub(crate) struct GuestWiring<'a> {
    pub(crate) storage_paths: &'a AgentStoragePaths,
    pub(crate) safe_mode: bool,
    pub(crate) executor: &'a ExecutorManager,
    pub(crate) config: &'a AgentConfig,
    pub(crate) skills: &'a AgentSkillApplication,
    pub(crate) mcp: &'a AgentMcpApplication,
    pub(crate) workspace: &'a Arc<dyn WorkspaceRootsPort>,
    pub(crate) files: &'a WorkspaceFsService,
    pub(crate) workers: &'a BackgroundWorkerGroup,
    pub(crate) blocking: &'a Arc<dyn BlockingOperationPort>,
}

/// The plugins, their hooks, and the Agent methods their guests call — a
/// handle the kernel fills once it exists, since the guest host is built
/// first.
pub(crate) fn open_guests(
    wiring: GuestWiring<'_>,
) -> Result<(AgentPackages, Arc<HooksEngine>, GuestActions), String> {
    let guest_actions = GuestActions::default();
    let host_bridge = AgentHostBridge::default();
    let (packages, hooks) = super::open_packages(
        wiring.storage_paths,
        wiring.safe_mode,
        wiring.executor,
        wiring.config,
        wiring.skills,
        wiring.mcp,
        host_bridge.clone(),
        |guests| {
            guest_host(
                wiring.executor,
                wiring.config,
                wiring.blocking.clone(),
                GuestReach {
                    workspace: wiring.workspace.clone(),
                    files: wiring.files.clone(),
                    agent: guest_actions.clone(),
                    host_bridge: host_bridge.clone(),
                },
                wiring.workers.clone(),
                guests,
            )
        },
    )?;
    Ok((packages, hooks, guest_actions))
}
