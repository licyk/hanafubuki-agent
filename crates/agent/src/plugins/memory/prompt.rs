//! The memory context of every sampling step: the published summary, read
//! as it stands when the step starts and shown after every stable section of
//! the request, and the step's memory policy, which the kernel asks how the
//! step's answers carry citations and whether external content pollutes the
//! session's contribution.

use std::sync::Arc;

use hanafubuki_agent_contracts::{
    AgentMemoryStep, AgentMemoryStepPolicy, AgentProcessedMemoryAnswer, ContextRenderer,
    ContextRole, ContextSectionKind, ContextSlot, PromptContributor, PromptFragment,
    PromptPrepareFuture, PromptRequest, PromptStep, TurnExtensions,
};
use hanafubuki_agent_foundation::cancellation::CancellationToken;
use hanafubuki_agent_memory::AgentMemoryContext;

use crate::memory::memory_stream_visible_prefix_len;
use crate::AgentMemoryApplication;

/// The Skill catalog's rank is 0; memory is prepared after it.
const MEMORY_PROMPT_RANK: u32 = 1;

const AGENT_MEMORY: ContextSectionKind = ContextSectionKind::fixed("agent_memory");

/// How the model is shown the summary: in the last slot, since it may change
/// on any sampling step.
pub(super) const MEMORY_RENDERER: ContextRenderer = ContextRenderer {
    kind: AGENT_MEMORY,
    slot: ContextSlot::Memory,
    order: 100,
    role: ContextRole::Developer,
    preamble: "[Application-derived cross-session memory. Current user instructions, project policy and freshly verified evidence take precedence.]\n",
    epilogue: "",
    versioned: false,
};

/// The summary a step was given, as the step's prepared value.
struct ServedMemory(AgentMemoryContext);

/// Loads the memory summary for each sampling step and renders it.
pub(super) struct MemoryPrompt {
    pub(super) memory: AgentMemoryApplication,
}

impl PromptContributor for MemoryPrompt {
    fn id(&self) -> &str {
        "memory"
    }

    fn rank(&self) -> u32 {
        MEMORY_PROMPT_RANK
    }

    /// The step's policy, always, and the summary while retrieval is enabled
    /// and one is published. A summary that cannot be read is left out of
    /// the step, not the policy.
    fn prepare<'a>(
        &'a self,
        step: &'a PromptStep,
        cancellation: CancellationToken,
    ) -> PromptPrepareFuture<'a> {
        Box::pin(async move {
            if cancellation.is_cancelled() {
                return Err("Agent memory context load cancelled".to_string());
            }
            let settings = self.memory.settings()?;
            let version = self.memory.session_version(step.session_id, &settings);
            let context = self
                .memory
                .load_prompt_context(&settings, version)
                .unwrap_or_else(|error| {
                    log::warn!("Agent memory context unavailable: {error}");
                    None
                });
            let mut prepared = TurnExtensions::default().with(Arc::new(AgentMemoryStep {
                policy: Arc::new(MemoryStepPolicy {
                    memory: self.memory.clone(),
                    version,
                    generation: context.as_ref().map_or(0, |c| c.generation),
                }),
            }));
            if let Some(context) = context {
                prepared.insert(Arc::new(ServedMemory(context)));
            }
            Ok(prepared)
        })
    }

    fn contribute(&self, request: &PromptRequest<'_>) -> Vec<PromptFragment> {
        memory_fragment(request).into_iter().collect()
    }
}

/// The summary the request's step was served, carrying its generation as
/// its version.
fn memory_fragment(request: &PromptRequest<'_>) -> Option<PromptFragment> {
    let ServedMemory(context) = request.prepared?.get::<ServedMemory>()?;
    if context.summary.trim().is_empty() {
        return None;
    }
    Some(PromptFragment {
        kind: AGENT_MEMORY,
        version: Some(context.generation.to_string()),
        content: context.summary.clone(),
    })
}

/// The memory settings and store as they stand when the kernel asks.
struct MemoryStepPolicy {
    version: hanafubuki_agent_foundation::memory_version::MemoryVersion,
    generation: u64,
    memory: AgentMemoryApplication,
}

impl AgentMemoryStepPolicy for MemoryStepPolicy {
    fn excludes_external_context(&self) -> Result<bool, String> {
        self.memory.excludes_external_context()
    }

    fn visible_stream_prefix_len(&self, text: &str) -> Result<usize, String> {
        Ok(memory_stream_visible_prefix_len(text))
    }

    fn process_final_answer(&self, text: &str) -> Result<AgentProcessedMemoryAnswer, String> {
        self.memory
            .process_final_answer(self.version, self.generation, text)
    }
}

#[cfg(test)]
mod tests;
