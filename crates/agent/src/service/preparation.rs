//! Join the independent reads before constructing any network-dependent service.

use super::workspace;
use super::{AgentHostPorts, AgentSkillApplication, SkillRoots};
use crate::network::AppliedNetwork;
use crate::NetworkSettingsPort;
use hanafubuki_agent_execution::AgentExecutionService;
use hanafubuki_agent_foundation::{blocking::BlockingOperationPort, proxy::HttpProxy};
use hanafubuki_agent_process::executor::ExecutorManager;
use hanafubuki_agent_workspace_fs::WorkspaceFsService;
use std::sync::Arc;

pub(super) struct Prepared {
    pub(super) primary_root: std::path::PathBuf,
    pub(super) files: WorkspaceFsService,
    pub(super) skills: AgentSkillApplication,
    pub(super) network: Arc<AppliedNetwork>,
    pub(super) proxy: HttpProxy,
}

pub(super) fn prepare(
    host: &AgentHostPorts,
    skill_roots: SkillRoots,
    executions: &AgentExecutionService,
    executor: ExecutorManager,
    blocking: &dyn BlockingOperationPort,
) -> Result<Prepared, String> {
    let workspace = &host.workspace;
    let source = host.network.clone();
    let network = hanafubuki_agent_foundation::blocking::run_blocking_operation(
        blocking,
        "network initialization",
        move || {
            hanafubuki_agent_foundation::startup_timings::mark("network");
            let network = crate::network::AppliedNetwork::new(source, executor)?;
            let proxy = network.http_proxy()?;
            hanafubuki_agent_foundation::startup_timings::mark("network_ready");
            Ok::<_, String>((network, proxy))
        },
    );
    // The constructor already runs on a blocking worker. Join both
    // branches even on failure before any MCP or plugin can start.
    let (network, opened) =
        futures_lite::future::block_on(futures_lite::future::zip(network, async {
            hanafubuki_agent_foundation::panic::catch_panic(|| {
                let (root, files) = workspace::open_workspace(workspace.as_ref(), executions)?;
                let skills = AgentSkillApplication::open(skill_roots, Some(workspace.clone()));
                hanafubuki_agent_foundation::startup_timings::mark("workspace_ready");
                Ok::<_, String>((root, files, skills))
            })
        }));
    let (primary_root, files, skills) = opened??;
    let (network, proxy) = network??;

    Ok(Prepared {
        primary_root,
        files,
        skills,
        network,
        proxy,
    })
}
