use super::host::AgentHostOptions;
use super::host::{
    agent_plugin_manifest, AgentHost, AgentPluginDescriptor, AgentPluginEventSink,
    AgentPluginInputs, AgentPluginRow,
};
use super::model_discovery::{ModelDiscovery, ModelDiscoveryPolicy};
use super::model_metadata_store::FileModelMetadataStore;
use super::session_driver::AgentSessionDriver;
use super::skills::AgentSkillApplication;
use super::titles::AgentTitleApplication;
use super::wake::{AgentBackgroundEventSink, Wakes};
use super::{
    AgentHostInstructions, AgentInstanceInputs, AgentMemoryApplication, AgentStoragePaths,
    HostContextPort, NetworkSettingsPort, SkillRoots, WorkspaceRootsPort,
};
use hanafubuki_agent_approval::ApprovalService;
use hanafubuki_agent_config::AgentConfig;
use hanafubuki_agent_execution::AgentExecutionService;
use hanafubuki_agent_foundation::background_worker::BackgroundWorkerGroup;
use hanafubuki_agent_foundation::secrets::SecretStore;
use hanafubuki_agent_history::{AgentHistoryPaths, FileAgentHistoryStore};
use hanafubuki_agent_kernel::{AgentKernelRegistries, AgentService, AgentSessionId};
use hanafubuki_agent_mcp::{FoundationMcpSecretStore, McpEventSink, McpManager};
#[cfg(any(test, feature = "test-support"))]
use hanafubuki_agent_process::executor::ExecutorManager;
use hanafubuki_agent_workspace_fs::WorkspaceFsService;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

mod construction_guard;
use construction_guard::StopWorkersUnlessBuilt;
mod live_sessions;
pub use live_sessions::{AgentLiveSession, AgentWaiting};
mod task_manager;
pub use task_manager::{AgentTaskAction, AgentTaskDetails, AgentTaskView};
mod background;
mod background_recovery;
mod background_terminals;
mod children;
mod compression;
mod export;
mod extensions;
mod features;
mod goal;
mod history;
mod mcp;
pub(crate) use mcp::AgentMcpApplication;
pub use mcp::{
    McpApplicationSnapshot, McpCredentialPresence, McpCredentialsWriteRequest,
    McpLocalPolicySummary, McpLocalServerStatus, McpLocalStatusSnapshot, McpOAuthCallbackRequest,
    McpOAuthCancelRequest, McpOAuthLoginRequest, McpPluginServer, McpPluginServerSnapshot,
    McpServerDeleteRequest, McpServerWriteRequest, McpToolSnapshot, SkillMcpDependencyStatus,
};
mod plugins;
pub use plugins::AgentPluginOverview;
pub use plugins::AgentSettingsView;
mod inputs;
mod interface_state;
pub use inputs::{AgentInputReceipt, AgentInputState, AgentInputTicket, AgentSubmittedInput};
mod themes;
pub use interface_state::{AgentInterfacePatch, AgentInterfaceState, AgentsMarks};
mod file_references;
mod presentation;
pub use file_references::{AgentFileReference, AgentFileReferencePage, AgentItemFileReferences};
pub use presentation::{AgentPresentedPage, AgentTranscriptEntry, AgentTranscriptReview};
mod project_group;
pub use project_group::{
    group_project_sessions, session_project_group, AgentProjectGroup, AgentProjectPage,
};
mod projections;
mod review;
pub use projections::AgentRunProjection;
mod provider;
pub(crate) use provider::{
    configured_model_facts, resolve_provider_definition, resolve_session_provider,
    resolve_settings_provider, ResolvedAgentProvider, ResolvedModelPolicy,
};
pub use provider::{
    AgentListedModel, AgentModelPolicyWriteRequest, AgentProviderDeleteRequest, AgentProviderDraft,
    AgentProviderEnabledRequest, AgentProviderModelCatalogRequest, AgentProviderModelCatalogResult,
    AgentProviderRegistrySnapshot, AgentProviderWriteRequest, AgentSessionModelSelectionRequest,
    AgentSessionReasoningEffortRequest,
};
mod session_status;
mod warnings;
pub use session_status::AgentSessionStatusView;
mod sessions;
pub use sessions::AgentEditFromTurn;
mod settings;
pub use settings::{
    package_setting_key, reasoning_effort_choices, SettingsAction, SettingsActionOutcome,
    SettingsActionRequest, SettingsActionScope, SettingsCatalog, SettingsCollection,
    SettingsRecord, SettingsToolChoices,
};
mod skill_operations;
pub use skill_operations::{AgentSkillSessionState, LocalSkillInstallRequest};
#[cfg(test)]
mod test_access;
mod tui_preferences;
pub use tui_preferences::AgentStandaloneSettingsView;
mod turns;
pub(crate) mod workspace;
mod workspace_diff;
mod worktree;
pub use worktree::AgentWorktree;
mod hooks;
pub use hooks::{AgentHook, AgentHookHandler, AgentHooks};
mod guests;
mod packages;
mod roles;

/// What the application hands the Agent when it builds it.
pub struct AgentServiceInputs {
    /// The Agent's configuration, in the directory the host names.
    pub config: AgentConfig,
    /// The Agent's storage, under the data directory the host names.
    pub storage_paths: AgentStoragePaths,
    pub skill_roots: SkillRoots,
    /// The Agent runtime's blocking pool (`ContainedRuntime::blocking_port`).
    pub blocking: Arc<dyn hanafubuki_agent_foundation::blocking::BlockingOperationPort>,
    pub mcp_event_sink: Arc<dyn McpEventSink>,
    pub plugin_event_sink: Arc<dyn AgentPluginEventSink>,
    /// Told when a root is to be woken for its background work.
    pub background_event_sink: Arc<dyn AgentBackgroundEventSink>,
    /// What the embedding host supplies.
    pub host: AgentHostPorts,
    /// This instance's start options, fault sink and Executor.
    pub instance: AgentInstanceInputs,
}

/// The host interface: what an embedding application adds to the Agent.
/// Built for every Agent instance, since plugin rows are mounted once.
pub struct AgentHostPorts {
    /// The host's plugins, mounted after the Agent's capability plugins and
    /// before its context plugins, each with its descriptor: its name (the
    /// row's plugin name), its summary and its options.
    pub plugins: Vec<(AgentPluginRow, AgentPluginDescriptor)>,
    /// Where the Agent works.
    pub workspace: Arc<dyn WorkspaceRootsPort>,
    /// The context steering carries.
    pub steering_context: Arc<dyn HostContextPort>,
    /// Who the Agent is, and what the host adds to the base instructions.
    pub instructions: AgentHostInstructions,
    /// The proxy the Agent's HTTP clients use.
    pub network: Arc<dyn NetworkSettingsPort>,
    /// Where MCP OAuth tokens are kept (the platform's secure store).
    pub secrets: Arc<dyn SecretStore>,
}

#[derive(Clone)]
pub struct AgentApplicationService {
    config: AgentConfig,
    pub(crate) core: AgentService,
    /// Drives child sessions, and prepares every turn the facade admits.
    driver: AgentSessionDriver,
    /// Held while a side conversation is found or opened, so a parent never
    /// gets two.
    interface_storage: Arc<interface_state::InterfaceStorage>,
    side_conversations: Arc<parking_lot::Mutex<()>>,
    inputs: Arc<inputs::InputQueues>,
    executions: AgentExecutionService,
    git_queries: hanafubuki_agent_worktree::GitQueries,
    skills: AgentSkillApplication,
    memory: AgentMemoryApplication,
    accepting: Arc<AtomicBool>,
    workers: BackgroundWorkerGroup,
    memory_workers: BackgroundWorkerGroup,
    mcp: Arc<McpManager>,
    mcp_application: AgentMcpApplication,
    blocking: Arc<dyn hanafubuki_agent_foundation::blocking::BlockingOperationPort>,
    provider_configuration_gate: Arc<tokio::sync::Mutex<()>>,
    /// The host's network settings, which the MCP client follows.
    network: Arc<crate::network::AppliedNetwork>,
    /// The host's workspace roots, which file search also reads.
    pub(crate) workspace: Arc<dyn WorkspaceRootsPort>,
    /// Renders the host context steering carries.
    pub(crate) steering_context: Arc<dyn HostContextPort>,
    /// The base instructions with the host's additions.
    pub(crate) base_instructions: Arc<str>,
    /// Whether [`Self::base_instructions`] is the person's text, which no
    /// model's template may replace.
    pub(crate) base_instructions_configured: bool,
    host: Arc<AgentHost>,
    /// The installed plugins, whose content the Skills, MCP and hooks follow.
    packages: crate::packages::AgentPackages,
    /// Told of the plugins' changes, and of the installed plugins'.
    plugin_events: Arc<dyn AgentPluginEventSink>,
    /// The roles, rebuilt whenever the settings or the packages are.
    roles: Arc<crate::roles::AgentRoles>,
    /// The workspace policy, for user image attachments and their preview.
    pub(crate) files: WorkspaceFsService,
    /// Where this instance's kernel faults go (the slot that started it).
    pub(crate) kernel_faults: Arc<dyn hanafubuki_agent_kernel::AgentKernelFaultSink>,
    /// Lists the Providers' models in the background.
    discovery: ModelDiscovery,
    /// The host's background sink and the roots' pauses, shared with the
    /// `agent-wake` core row.
    pub(crate) wakes: Wakes,
}

impl AgentApplicationService {
    /// Establish a coherent raw Agent storage boundary for App diagnostics.
    pub fn flush_for_diagnostics(&self) -> Result<(), String> {
        self.core
            .flush_for_diagnostics()
            .map_err(|error| error.to_string())
    }

    /// The test Agent: built and recovered. It discovers no models by
    /// itself, whatever its settings say, and tells no one of its wakes.
    #[cfg(any(test, feature = "test-support"))]
    pub fn new_with_host(
        config: AgentConfig,
        host: AgentHostPorts,
        storage_paths: AgentStoragePaths,
        skill_roots: SkillRoots,
        executor: ExecutorManager,
    ) -> Result<Self, String> {
        Self::new_with_host_discovering(
            config,
            host,
            storage_paths,
            skill_roots,
            executor,
            ModelDiscoveryPolicy::OFF,
            Arc::new(super::wake::NoopAgentBackgroundEventSink),
        )
    }

    /// [`Self::new_with_host`], discovering models under `discovery` and
    /// telling `background` of its wakes.
    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn new_with_host_discovering(
        config: AgentConfig,
        host: AgentHostPorts,
        storage_paths: AgentStoragePaths,
        skill_roots: SkillRoots,
        executor: ExecutorManager,
        discovery: ModelDiscoveryPolicy,
        background: Arc<dyn AgentBackgroundEventSink>,
    ) -> Result<Self, String> {
        let service = Self::construct(
            AgentServiceInputs {
                config,
                storage_paths,
                skill_roots,
                blocking: Arc::new(crate::test_support::TestBlockingOperationPort),
                mcp_event_sink: Arc::new(hanafubuki_agent_mcp::NoopMcpEventSink),
                plugin_event_sink: Arc::new(super::host::NoopAgentPluginEventSink),
                background_event_sink: background,
                host,
                instance: AgentInstanceInputs {
                    executor: executor.owned_by(
                        hanafubuki_agent_process::process_groups::ProcessOwnerGroup::new(),
                    ),
                    ..AgentInstanceInputs::default()
                },
            },
            hanafubuki_agent_host::RestartPolicy::default(),
            discovery,
        )?;
        service.recover()?;
        Ok(service)
    }

    /// The test Agent over [`crate::test_support::test_host`]: built and
    /// recovered.
    #[cfg(test)]
    pub(crate) fn new(
        paths: &crate::test_support::TestPaths,
        config: AgentConfig,
        storage_paths: AgentStoragePaths,
        skill_roots: SkillRoots,
        executor: ExecutorManager,
    ) -> Result<Self, String> {
        let host = crate::test_support::test_host(paths);
        Self::new_with_host(config, host, storage_paths, skill_roots, executor)
    }

    /// The test Agent before recovery, as composition's constructor returns
    /// it to the start-up sequence.
    #[cfg(test)]
    pub(crate) fn new_unrecovered(
        config: AgentConfig,
        host: AgentHostPorts,
        storage_paths: AgentStoragePaths,
        skill_roots: SkillRoots,
        instance: AgentInstanceInputs,
    ) -> Result<Self, String> {
        Self::construct(
            AgentServiceInputs {
                config,
                storage_paths,
                skill_roots,
                blocking: Arc::new(crate::test_support::TestBlockingOperationPort),
                mcp_event_sink: Arc::new(hanafubuki_agent_mcp::NoopMcpEventSink),
                plugin_event_sink: Arc::new(super::host::NoopAgentPluginEventSink),
                background_event_sink: Arc::new(super::wake::NoopAgentBackgroundEventSink),
                host,
                instance,
            },
            hanafubuki_agent_host::RestartPolicy::default(),
            ModelDiscoveryPolicy::OFF,
        )
    }

    /// The test Agent with `extra` as the host's plugin rows: test plugins
    /// that run beside the real ones. A faulted plugin is not restarted by
    /// itself, so a test can watch it stay failed until its retry;
    /// `tests::plugin_host` covers the automatic restart.
    #[cfg(test)]
    pub(crate) fn new_with_test_plugins(
        paths: &crate::test_support::TestPaths,
        config: AgentConfig,
        storage_paths: AgentStoragePaths,
        skill_roots: SkillRoots,
        extra: Vec<(AgentPluginRow, AgentPluginDescriptor)>,
    ) -> Result<Self, String> {
        let mut host = crate::test_support::test_host(paths);
        host.plugins = extra;
        let service = Self::construct(
            AgentServiceInputs {
                config,
                storage_paths,
                skill_roots,
                blocking: Arc::new(crate::test_support::TestBlockingOperationPort),
                mcp_event_sink: Arc::new(hanafubuki_agent_mcp::NoopMcpEventSink),
                plugin_event_sink: Arc::new(super::host::NoopAgentPluginEventSink),
                background_event_sink: Arc::new(super::wake::NoopAgentBackgroundEventSink),
                host,
                instance: AgentInstanceInputs::default(),
            },
            hanafubuki_agent_host::RestartPolicy {
                delays: Vec::new(),
                window: std::time::Duration::ZERO,
            },
            ModelDiscoveryPolicy::OFF,
        )?;
        service.recover()?;
        Ok(service)
    }

    /// Builds the Agent from `inputs`. Its durable sessions are not loaded
    /// yet: the caller runs [`Self::recover`] next, before anything else uses
    /// the service.
    pub fn open(inputs: AgentServiceInputs) -> Result<Self, String> {
        Self::construct(
            inputs,
            hanafubuki_agent_host::RestartPolicy::default(),
            ModelDiscoveryPolicy::AUTOMATIC,
        )
    }

    fn construct(
        inputs: AgentServiceInputs,
        plugin_restarts: hanafubuki_agent_host::RestartPolicy,
        discovery: ModelDiscoveryPolicy,
    ) -> Result<Self, String> {
        let AgentServiceInputs {
            config,
            storage_paths,
            skill_roots,
            blocking,
            mcp_event_sink,
            plugin_event_sink,
            background_event_sink,
            host,
            instance,
        } = inputs;
        // Every process this instance starts is in its owner group.
        let executor = instance.executor.clone();
        let kernel_faults = instance.kernel_faults.clone();
        let accepting = Arc::new(AtomicBool::new(true));
        // Loaded before the plugin host derives its rows from them.
        config.settings()?;
        let executions = AgentExecutionService::new(executor.clone());
        let workspace = host.workspace;
        let network_executor = executor.clone();
        let network = hanafubuki_agent_foundation::blocking::run_blocking_operation(
            blocking.as_ref(),
            "network initialization",
            move || {
                hanafubuki_agent_foundation::startup_timings::mark("network");
                let network = crate::network::AppliedNetwork::new(host.network, network_executor)?;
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
                    let (root, files) = workspace::open_workspace(workspace.as_ref(), &executions)?;
                    let skills = AgentSkillApplication::open(skill_roots, Some(workspace.clone()));
                    hanafubuki_agent_foundation::startup_timings::mark("workspace_ready");
                    Ok::<_, String>((root, files, skills))
                })
            }));
        let (primary_root, files, skills) = opened??;
        let (network, proxy) = network??;
        let approvals = ApprovalService::manual();
        // The Agent's threads: history writers, MCP stdio readers and the
        // memory supervisor. Contained, like the Agent runtime's; a member
        // that panics is a kernel fault.
        let worker_faults = kernel_faults.clone();
        let on_panic: hanafubuki_agent_foundation::background_worker::WorkerPanicHandler =
            Arc::new(move |worker: &str, message: &str| {
                worker_faults.kernel_fault(&format!("worker {worker}"), message);
            });
        let workers = BackgroundWorkerGroup::contained_with_panic_handler(on_panic.clone());
        let memory_workers =
            BackgroundWorkerGroup::contained_with_panic_handler(Arc::new(|worker, _| {
                log::error!("memory worker {worker} stopped after a panic")
            }));
        // A step below that fails stops what the steps before it started.
        let unbuilt = StopWorkersUnlessBuilt::new([memory_workers.clone(), workers.clone()]);
        let mcp_application = AgentMcpApplication::open(
            &proxy,
            &executor,
            workers.clone(),
            mcp_event_sink,
            config.mcp().clone(),
            Arc::new(FoundationMcpSecretStore::new(host.secrets)),
            blocking.clone(),
        )?;
        let mcp = mcp_application.mcp.clone();
        let (packages, hooks, guest_actions) = packages::open_guests(packages::GuestWiring {
            storage_paths: &storage_paths,
            safe_mode: instance.options.safe_mode,
            executor: &executor,
            config: &config,
            skills: &skills,
            mcp: &mcp_application,
            workspace: &workspace,
            files: &files,
            workers: &workers,
            blocking: &blocking,
        })?;
        let history_store = open_history_store(&storage_paths, &instance, &workers)?;
        // The kernel reads the registries the host's plugins fill; the
        // `titles` plugin reads and titles the kernel's sessions.
        let registries = AgentKernelRegistries::default();
        let model_metadata = Arc::new(FileModelMetadataStore::open(
            storage_paths.model_metadata_file.clone(),
            &workers,
        )?);
        let core = AgentService::without_default_model_reporting_faults(
            registries.clone(),
            history_store.clone(),
            approvals.clone(),
            kernel_faults.clone(),
            model_metadata,
        );
        core.set_model_proxy(proxy);
        guest_actions.fill(core.clone());
        let discovery = ModelDiscovery::start(discovery, core.clone(), config.clone(), &workers)?;
        let memory = AgentMemoryApplication::new(
            config.clone(),
            core.clone(),
            storage_paths.memory_root,
            history_store,
            memory_workers.clone(),
        );
        let host_instructions = crate::configured_instructions::host_instructions(
            &config,
            &host.instructions,
            &primary_root,
        );
        let (base_instructions, base_instructions_configured) =
            crate::configured_instructions::base(&host_instructions);
        let wakes = Wakes::new(background_event_sink);
        let driver = AgentSessionDriver::new(
            core.clone(),
            config.clone(),
            registries.clone(),
            executions.clone(),
            workspace.clone(),
            blocking.clone(),
            base_instructions.clone(),
            base_instructions_configured,
            discovery.clone(),
        );
        let roles = Arc::new(crate::roles::AgentRoles::load(
            &config,
            packages.loaded().roles(),
            primary_root,
        ));
        let plugin_host = Arc::new(AgentHost::new(
            registries,
            blocking.clone(),
            config.clone(),
            network.clone(),
            plugin_event_sink.clone(),
            agent_plugin_manifest(
                AgentPluginInputs {
                    user_instructions_dir: storage_paths.root.clone(),
                    application: host.instructions.application.clone(),
                    workspace: workspace.clone(),
                    files: files.clone(),
                    executions: executions.clone(),
                    executor: executor.clone(),
                    mcp: mcp.clone(),
                    memory: memory.clone(),
                    skills: skills.clone(),
                    mcp_application: mcp_application.clone(),
                    titles: AgentTitleApplication::new(core.clone(), config.clone()),
                    conversations: crate::conversation_reader::AgentConversationReader::new(
                        core.clone(),
                        config.clone(),
                    ),
                    goals: crate::goals::AgentGoalApplication::new(core.clone()),
                    driver: driver.clone(),
                    roles: crate::roles::AgentRoleCatalogReader::new(roles.clone()),
                    worktrees: hanafubuki_agent_worktree::WorktreeManager::new(
                        storage_paths.worktrees_root.clone(),
                        executor.clone(),
                    ),
                    git: hanafubuki_agent_worktree::GitQueries::new(executor.clone()),
                    hooks,
                    packages: crate::packages::PackageReload {
                        packages: packages.clone(),
                        config: config.clone(),
                        blocking: blocking.clone(),
                        roles: roles.clone(),
                        faults: kernel_faults.clone(),
                    },
                    working_directory: hooks::working_directory(driver.clone()),
                    wakes: wakes.clone(),
                },
                host.plugins,
            ),
            AgentHostOptions {
                safe_mode: instance.options.safe_mode,
                kernel_faults: kernel_faults.clone(),
                restart_policy: plugin_restarts,
            },
        )?);
        unbuilt.built();
        Ok(Self {
            config,
            core,
            driver,
            interface_storage: Arc::new(interface_state::InterfaceStorage::new(
                storage_paths.root.clone(),
            )),
            side_conversations: Arc::new(parking_lot::Mutex::new(())),
            inputs: Default::default(),
            git_queries: hanafubuki_agent_worktree::GitQueries::new(executor),
            executions,
            skills,
            memory,
            accepting,
            workers,
            memory_workers,
            mcp,
            mcp_application,
            blocking,
            provider_configuration_gate: Arc::new(tokio::sync::Mutex::new(())),
            network,
            workspace,
            steering_context: host.steering_context,
            base_instructions,
            base_instructions_configured,
            host: plugin_host,
            packages,
            plugin_events: plugin_event_sink,
            roles,
            files,
            kernel_faults,
            discovery,
            wakes,
        })
    }

    /// Loads the durable sessions, once, before the service is used. Each
    /// session is materialized with an unavailable transport: the exact
    /// Provider is resolved per session before its next model operation, so
    /// one global Provider can never retarget history. A session that fails
    /// to load is quarantined and listed in the report; only a failure to
    /// read the history index fails recovery.
    pub fn recover(&self) -> Result<hanafubuki_agent_kernel::AgentRecoveryReport, String> {
        let report = self
            .core
            .recover_sessions()
            .map_err(|error| error.to_string())?;
        if report.restored > 0 {
            log::info!(
                "restored {} durable Agent conversation sessions",
                report.restored
            );
        }
        if !report.quarantined.is_empty() {
            log::error!(
                "{} Agent conversation session(s) quarantined; their files are kept",
                report.quarantined.len()
            );
        }
        self.reconcile_recovered_execution_activities();
        let lost = self.lost_background_work(
            report.interrupted_turns.iter().copied().collect(),
            report.interrupted_executions.clone(),
        );
        for diagnostic in self.report_lost_background_work(lost) {
            log::error!("{}: {}", diagnostic.worker, diagnostic.message);
        }
        Ok(report)
    }

    pub fn memory(&self) -> &AgentMemoryApplication {
        &self.memory
    }

    /// Read an `apply_patch` argument into per-file diffs for the interface.
    ///
    /// The interface carried its own reader until this existed, and the two
    /// disagreed: a patch this backend rejected could still be painted as a
    /// clean diff, so the user saw `+1 −1` on a file the tool had refused.
    /// Rust owns the format; the interface renders what Rust read.
    ///
    /// Pure and bounded — no filesystem, no policy, no resolution. Whether the
    /// paths exist, lie in the workspace, or still match their preimage is
    /// decided by `prepare`, not here.
    pub fn preview_patch(&self, patch: &str) -> hanafubuki_agent_workspace_fs::PatchPreview {
        hanafubuki_agent_workspace_fs::preview_patch(patch)
    }

    /// The workspace roots as the host's port reads them now, the one
    /// relative paths resolve against first.
    pub fn workspace_roots(&self) -> Result<crate::AgentWorkspaceRoots, String> {
        self.workspace.roots()
    }

    pub fn memory_status(&self) -> Result<hanafubuki_agent_memory::AgentMemoryStatus, String> {
        self.memory.status()
    }

    pub fn memory_session_contribution(
        &self,
        session_id: AgentSessionId,
    ) -> Result<(hanafubuki_agent_memory::AgentMemoryContributionMode, u64), String> {
        self.activate_session(session_id)
            .map_err(|error| error.to_string())?;
        let state = self
            .core
            .session_memory_contribution(session_id)
            .map_err(|error| error.to_string())?;
        Ok((state.mode, state.revision))
    }

    pub fn set_memory_session_contribution(
        &self,
        session_id: AgentSessionId,
        expected_revision: u64,
        enabled: bool,
    ) -> Result<(hanafubuki_agent_memory::AgentMemoryContributionMode, u64), String> {
        self.activate_session(session_id)
            .map_err(|error| error.to_string())?;
        // The memory plugin's observer records the committed state in the
        // memory store, and signals a memory scan, before this returns.
        let state = self
            .core
            .set_session_memory_contribution(session_id, expected_revision, enabled)
            .map_err(|error| error.to_string())?;
        Ok((state.mode, state.revision))
    }

    pub fn reset_memory(&self, expected_generation: u64) -> Result<u64, String> {
        self.memory.reset(expected_generation)
    }

    /// What the reads of the configuration files had to fix since the
    /// configuration was opened, oldest first.
    pub fn config_recoveries(&self) -> Vec<hanafubuki_agent_config::AgentConfigRecovery> {
        self.config.recoveries()
    }

    /// What the layers of `config.toml` hold that the settings cannot use:
    /// unknown keys, values the layer below replaces, and plugin options
    /// that do not fit their plugin's.
    pub fn config_layer_warnings(&self) -> Result<Vec<String>, String> {
        let mut warnings = self.config.layer_warnings()?;
        warnings.extend(self.host.option_issues(&self.config.settings()?));
        Ok(warnings)
    }
}

/// The history store under `storage_paths`, its index rebuilt first when
/// `instance`'s start asks for it.
fn open_history_store(
    storage_paths: &AgentStoragePaths,
    instance: &AgentInstanceInputs,
    workers: &BackgroundWorkerGroup,
) -> Result<Arc<FileAgentHistoryStore>, String> {
    let paths = AgentHistoryPaths::under(storage_paths.history_root.clone());
    let refusals = instance.history_refusals.clone();
    if instance.options.rebuild_history_index {
        FileAgentHistoryStore::open_rebuilding_index(paths, workers.clone(), refusals)
    } else {
        FileAgentHistoryStore::open_reporting_refusals(paths, workers.clone(), refusals)
    }
    .map(Arc::new)
    .map_err(|error| error.to_string())
}
