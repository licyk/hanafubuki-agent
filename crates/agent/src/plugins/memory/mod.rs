//! The `memory` plugin: the memory context and policy of every sampling
//! step, the Agent memory tools, planned per sampling step from the memory
//! settings as they stand at that step, and the observer that keeps the
//! memory store in step with what the kernel commits.

mod observer;
mod presenter;
mod prompt;
mod tools;

use std::sync::Arc;

use hanafubuki_agent_contracts::{
    AgentToolError, AgentToolSource, ContextRendererRegistry, ObserverRegistry,
    PromptContributorRegistry, Register, ToolFuture, ToolPresenterRegistry, ToolSourceContribution,
    ToolSourceRegistry, ToolSourceStep,
};
use kardia_core::{Context, Inject, PluginDef, Service};

use self::observer::MemoryObserver;
use self::prompt::{MemoryPrompt, MEMORY_RENDERER};
#[cfg(test)]
pub(crate) use self::tools::memory_tools;
use crate::AgentMemoryApplication;

/// Registers the memory prompt contributor and its renderer, the memory tool
/// source and its tools' presenter, and the memory observer over `memory`.
pub(crate) fn memory_plugin(memory: AgentMemoryApplication) -> PluginDef {
    PluginDef::new(move |ctx: Context, _| {
        let memory = memory.clone();
        async move {
            let prompts = ctx.get::<PromptContributorRegistry>()?;
            prompts.register(Arc::new(MemoryPrompt {
                memory: memory.clone(),
            }))?;
            ctx.get::<ContextRendererRegistry>()?
                .register(MEMORY_RENDERER)?;
            let sources = ctx.get::<ToolSourceRegistry>()?;
            sources.register(Arc::new(MemoryToolSource {
                memory: memory.clone(),
            }))?;
            ctx.get::<ToolPresenterRegistry>()?
                .register(Arc::new(presenter::MemoryPresenter))?;
            let observers = ctx.get::<ObserverRegistry>()?;
            observers.register(Arc::new(MemoryObserver { memory }))?;
            Ok(())
        }
    })
    .name("memory")
    .inject(
        Inject::new()
            .with(PromptContributorRegistry::NAME)
            .with(ContextRendererRegistry::NAME)
            .with(ToolSourceRegistry::NAME)
            .with(ToolPresenterRegistry::NAME)
            .with(ObserverRegistry::NAME),
    )
}

/// Offers the dedicated tools while memory retrieval is enabled.
struct MemoryToolSource {
    memory: AgentMemoryApplication,
}

impl AgentToolSource for MemoryToolSource {
    fn id(&self) -> &str {
        "memory"
    }

    fn configuration_tool_names(&self) -> Vec<String> {
        tools::MEMORY_TOOL_NAMES
            .iter()
            .filter_map(|name| {
                hanafubuki_agent_tool_contracts::ToolName::namespaced(
                    vec!["memories".into()],
                    *name,
                )
                .ok()
                .map(|name| name.flattened_alias())
            })
            .collect()
    }

    fn contribute<'a>(
        &'a self,
        step: &'a ToolSourceStep,
    ) -> ToolFuture<'a, Result<ToolSourceContribution, AgentToolError>> {
        Box::pin(async move {
            if step.cancellation.is_cancelled() {
                return Err(AgentToolError::Cancelled);
            }
            let settings = self.memory.settings().map_err(AgentToolError::Failed)?;
            tools::memory_tools(
                self.memory.clone(),
                (settings.enabled && settings.use_memories && settings.dedicated_tools)
                    .then(|| self.memory.session_version(step.session_id, &settings)),
                step,
            )
            .map(ToolSourceContribution::from_tools)
        })
    }
}
