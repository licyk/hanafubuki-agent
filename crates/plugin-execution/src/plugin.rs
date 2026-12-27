use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use hanafubuki_agent_contracts::{
    ApprovalRuleRegistry, BlockingService, ContextRendererRegistry, PromptContributorRegistry,
    Register, ToolPresenterRegistry, ToolRegistry,
};
use hanafubuki_agent_execution::{AgentExecutionService, PlatformShell};
use hanafubuki_agent_foundation::background_worker::BackgroundWorkerGroup;
use kardia_core::{Context, Disposer, Inject, PluginDef, Service};

use crate::approval::GitCloneRequiresUser;
use crate::options::ExecutionOptions;
use crate::presenter::ExecPresenter;
use crate::prompt::{BackgroundTerminalsPrompt, BACKGROUND_TERMINALS_RENDERER};
use crate::tool::{ExecServices, ExecTool, ExecToolKind};

/// How long a stopping plugin waits for its output monitors and cleanup
/// retries; each observes cancellation within one poll.
const MONITOR_STOP_BOUND: Duration = Duration::from_secs(3);

/// Registers the execution tools over `executions`, which the host owns: it
/// also serves background terminals and is shut down after the plugins. Also
/// registers their presenter, the approval rule of the commands they run
/// and the guidance on background terminals. A change of its options is
/// taken in place, for the commands started after it (and the guidance's
/// next step): a restart would stop the output monitors of the running
/// ones.
pub fn execution_plugin(executions: AgentExecutionService) -> PluginDef {
    PluginDef::typed(move |ctx: Context, options: Arc<ExecutionOptions>| {
        let executions = executions.clone();
        async move {
            let tools = ctx.get::<ToolRegistry>()?;
            let presenters = ctx.get::<ToolPresenterRegistry>()?;
            let rules = ctx.get::<ApprovalRuleRegistry>()?;
            let prompts = ctx.get::<PromptContributorRegistry>()?;
            let renderers = ctx.get::<ContextRendererRegistry>()?;
            let blocking = ctx.get::<BlockingService>()?.arc().clone();
            // Agent threads: a panicking monitor ends only itself.
            let workers = BackgroundWorkerGroup::contained();
            let command_timeout_ms = Arc::new(AtomicU64::new(options.command_timeout_ms()));
            let user_command_timeout_ms =
                Arc::new(AtomicU64::new(options.user_command_timeout_ms()));
            let default_shell = Arc::new(parking_lot::RwLock::new(options.default_shell()));
            let shell_environment = Arc::new(parking_lot::RwLock::new(
                options
                    .shell_environment()
                    .map_err(kardia_core::Error::msg)?,
            ));
            let services = ExecServices {
                shell_environment: shell_environment.clone(),
                executions,
                workers: workers.clone(),
                blocking: blocking.clone(),
                command_timeout_ms: command_timeout_ms.clone(),
                user_command_timeout_ms: user_command_timeout_ms.clone(),
                default_shell: default_shell.clone(),
            };
            let updated = command_timeout_ms.clone();
            let updated_user = user_command_timeout_ms.clone();
            let updated_shell: Arc<parking_lot::RwLock<Option<PlatformShell>>> =
                default_shell.clone();
            ctx.on_update(move |options: &ExecutionOptions| {
                let Ok(environment) = options.shell_environment() else {
                    return false;
                };
                *shell_environment.write() = environment;
                updated.store(options.command_timeout_ms(), Ordering::Relaxed);
                updated_user.store(options.user_command_timeout_ms(), Ordering::Relaxed);
                *updated_shell.write() = options.default_shell();
                true
            })?;
            ctx.defer(
                "execution monitors",
                Disposer::future(move || async move {
                    let stopped = blocking
                        .run("agent execution monitors shutdown", move || {
                            workers.shutdown(Instant::now() + MONITOR_STOP_BOUND)
                        })
                        .await;
                    match stopped {
                        Ok(diagnostics) => {
                            for diagnostic in diagnostics {
                                log::warn!(
                                    "Agent execution worker {} did not stop: {}",
                                    diagnostic.worker,
                                    diagnostic.message
                                );
                            }
                        }
                        Err(error) => log::warn!("Agent execution workers did not stop: {error}"),
                    }
                }),
            )?;
            for kind in ExecToolKind::ALL {
                let tool =
                    ExecTool::new(kind, services.clone()).map_err(kardia_core::Error::new)?;
                tools.register(Arc::new(tool))?;
            }
            presenters.register(Arc::new(ExecPresenter))?;
            rules.register(Arc::new(GitCloneRequiresUser))?;
            prompts.register(Arc::new(BackgroundTerminalsPrompt { command_timeout_ms }))?;
            renderers.register(BACKGROUND_TERMINALS_RENDERER)?;
            Ok(())
        }
    })
    .name("execution")
    .inject(
        Inject::new()
            .with(ToolRegistry::NAME)
            .with(ToolPresenterRegistry::NAME)
            .with(ApprovalRuleRegistry::NAME)
            .with(PromptContributorRegistry::NAME)
            .with(ContextRendererRegistry::NAME)
            .with(BlockingService::NAME),
    )
}
