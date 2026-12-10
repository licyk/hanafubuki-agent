use hanafubuki_agent_model_api::ModelReasoningConfig;
use sha2::{Digest, Sha256};

use super::*;

#[cfg(test)]
mod tests;

/// What a compaction reads from the session under its lock: the history it
/// replaces, the windows it moves between, and the request that compacts it.
pub(super) struct CompactionSource {
    items: Vec<ConversationItem>,
    boundary: usize,
    item_ids: Vec<AgentHistoryItemId>,
    current_turn_suffix: Vec<AgentHistoryItem>,
    world_state_checkpoint: Option<ConversationItem>,
    pub(super) revision: AgentRevision,
    pub(super) window: AgentContextWindowSnapshot,
    pub(super) target_window: AgentContextWindowSnapshot,
    target_window_chain: Vec<AgentContextWindowSnapshot>,
    canonical_initial_context: ConversationItem,
    request: ModelRequest,
    pub(super) implementation: AgentCompactionImplementation,
    local_trim_prefix_ends: Vec<usize>,
    sampling_retry_policy: AgentSamplingRetryPolicy,
}

impl CompactionSource {
    pub(super) fn into_plan(
        self,
        identity: CompactionIdentity,
        phase: AgentCompactionPhase,
        cancellation: CancellationToken,
        transport: CompactionTransport,
        images: LoadedImages,
    ) -> CompactionPlan {
        let function_tools = transport.tool_plan.function_tools_only_specs();
        CompactionPlan {
            identity,
            phase,
            implementation: self.implementation,
            request: self.request,
            function_tools,
            next_tool_plan: transport.tool_plan,
            next_prompt: transport.prompt,
            model: transport.model,
            cancellation,
            source_items: self.items,
            source_boundary: self.boundary,
            source_item_ids: self.item_ids,
            current_turn_suffix: self.current_turn_suffix,
            world_state_checkpoint: self.world_state_checkpoint,
            source_revision: self.revision,
            source_window: self.window,
            target_window: self.target_window,
            target_window_chain: self.target_window_chain,
            canonical_initial_context: self.canonical_initial_context,
            local_trim_prefix_ends: self.local_trim_prefix_ends,
            sampling_retry_policy: self.sampling_retry_policy,
            images,
        }
    }
}

/// The history before the compaction boundary (a pre-turn or background
/// compaction keeps the current turn out of it), the next context window,
/// and the request that compacts that history with the session's compaction
/// implementation, carrying `reasoning` (`AgentService::request_reasoning`).
pub(super) fn compaction_source(
    record: &SessionRecord,
    phase: AgentCompactionPhase,
    turn_identity: Option<TurnIdentity>,
    images: &LoadedImages,
    transport: &CompactionTransport,
    reasoning: Option<ModelReasoningConfig>,
) -> Result<CompactionSource, AgentError> {
    let compaction_boundary = if matches!(
        phase,
        AgentCompactionPhase::PreTurn | AgentCompactionPhase::Background
    ) {
        let identity = turn_identity.ok_or_else(|| {
            AgentError::Protocol("pre-turn compaction is missing its turn identity".to_string())
        })?;
        record
            .conversation.history
            .iter()
            .position(|item| {
                matches!(&item.content, ConversationItem::TurnStart { turn_id } if *turn_id == identity.turn_id)
            })
            .ok_or(AgentError::TurnNotRunning)?
    } else {
        record.conversation.history.len()
    };
    let items = source_items(record, compaction_boundary);
    if items.is_empty() {
        return Err(AgentError::CompactionUnavailable);
    }
    let window = record.runtime.context_window;
    let target_window = window.next()?;
    let mut target_window_chain = match &record.conversation.model_context_boundary {
        AgentModelContextBoundary::Full => vec![window],
        AgentModelContextBoundary::Compacted { checkpoint } => checkpoint.window_chain.clone(),
    };
    target_window_chain.push(target_window);
    let (request, implementation, local_trim_prefix_ends) = compaction_request(
        record,
        &items,
        images,
        transport.model.as_ref(),
        &transport.tool_plan,
        reasoning,
    )?;
    Ok(CompactionSource {
        boundary: compaction_boundary,
        item_ids: record
            .conversation
            .history
            .iter()
            .map(|item| item.item_id)
            .collect(),
        current_turn_suffix: record.conversation.history[compaction_boundary..]
            .iter()
            .map(|item| item.as_ref().clone())
            .collect(),
        // The world state where the suffix begins: the current turn's own
        // updates, removals included, still apply to it in order.
        world_state_checkpoint: crate::model::full_world_state_checkpoint(
            &record.conversation.history[..compaction_boundary],
        ),
        items,
        revision: AgentRevision::new(record.status.revision),
        window,
        target_window,
        target_window_chain,
        canonical_initial_context: canonical_initial_context(record),
        request,
        implementation,
        local_trim_prefix_ends,
        sampling_retry_policy: record.settings.config.sampling_retry_policy,
    })
}

/// The history before `boundary` as a compaction reads it: projected over
/// the active compression blocks, whose summaries replace what they cover.
fn source_items(record: &SessionRecord, boundary: usize) -> Vec<ConversationItem> {
    let items = &record.conversation.history[..boundary];
    match super::super::compression::project_compaction_source(record, items) {
        Ok(Some(projected)) => projected,
        Ok(None) => history_contents(items),
        Err(message) => {
            log::warn!(
                "Agent context compression failed; the compaction reads the full history: {}",
                bounded_diagnostic(message)
            );
            history_contents(items)
        }
    }
}

/// The model request that compacts `source` with the session's compaction
/// implementation, and the local-trim prefix ends of its input. Its images
/// are placeholders when the session's model takes none, as a turn's are.
fn compaction_request(
    record: &SessionRecord,
    source: &[ConversationItem],
    images: &LoadedImages,
    model: &dyn ModelSession,
    tool_plan: &AgentToolPlan,
    reasoning: Option<ModelReasoningConfig>,
) -> Result<(ModelRequest, AgentCompactionImplementation, Vec<usize>), AgentError> {
    let (mut input, local_trim_prefix_ends) =
        build_compaction_input(source, images, record.settings.config.provider_protocol)?;
    let implementation =
        AgentCompactionImplementation::from(record.settings.config.compaction_capability);
    if model.compaction_capability() != record.settings.config.compaction_capability {
        return Err(AgentError::Protocol(
            "compaction transport capability changed after session creation".to_string(),
        ));
    }
    if implementation == AgentCompactionImplementation::LocalSummary {
        if let Some(task_plan) = record.runtime.task_plan.as_ref() {
            input.push(task_plan_model_input(task_plan));
        }
        input.push(ModelInputItem::user_text(
            record
                .settings
                .compaction_prompt
                .as_deref()
                .unwrap_or(SUMMARIZATION_PROMPT),
        ));
    } else if implementation == AgentCompactionImplementation::ResponsesCompactV2 {
        input.push(ModelInputItem::CompactionTrigger);
    }
    // The turn's tools, never called (`None`), as a replayed request keeps
    // its tools: the provider's cached prefix of instructions and tools
    // stays the turn's, and the history's tool calls and results go out
    // beside the tools that made them, on every protocol.
    let request = ModelRequest {
        model: record.settings.config.model.clone(),
        instructions: record.settings.config.effective_instructions(),
        input,
        tools: tool_plan.model_specs(),
        tool_choice: hanafubuki_agent_model_api::ModelToolChoice::None,
        parallel_tool_calls: tool_plan.parallel_tool_calls(),
        reasoning,
        output_format: None,
    };
    let request = if record.settings.effective_input_capabilities.image_input {
        request
    } else {
        hanafubuki_agent_model_api::sanitize_images_for_unsupported_input(&request).0
    };
    Ok((request, implementation, local_trim_prefix_ends))
}

fn build_compaction_input(
    source: &[ConversationItem],
    images: &LoadedImages,
    protocol: hanafubuki_agent_model_api::ModelApiProtocol,
) -> Result<(Vec<ModelInputItem>, Vec<usize>), AgentError> {
    let mut input = Vec::new();
    let mut trim_prefix_ends = Vec::new();
    let normalized = normalized_tool_pairs_for_model(source, protocol)?;
    for item in &normalized {
        // Capability snapshots are refreshed for the new window; the
        // summarizer reads conversation evidence, not superseded guidance.
        if matches!(item, ConversationItem::PromptContext { .. }) {
            continue;
        }
        if matches!(item, ConversationItem::TurnStart { .. }) && !input.is_empty() {
            trim_prefix_ends.push(input.len());
        }
        // A compaction's request sends back only the reasoning that
        // outlives its turn: it continues no turn.
        input.extend(item.reasoning_input(false));
        if let Some(model) = item.as_model_input_resolved(|image| images.bytes(image))? {
            input.push(model);
        }
    }
    Ok((input, trim_prefix_ends))
}

fn canonical_initial_context(record: &SessionRecord) -> ConversationItem {
    let mut content = String::new();
    content.push_str("Window-start mode: ");
    content.push_str(match record.settings.config.mode {
        crate::AgentSessionMode::Default => "default",
        crate::AgentSessionMode::Plan => "plan",
    });
    content.push('\n');
    if let Some(task_plan) = record.runtime.task_plan.as_ref() {
        content.push_str("\nWindow-start task checklist:\n");
        if let Ok(encoded) = serde_json::to_string(task_plan) {
            content.push_str(&encoded);
        }
    }
    let mut hasher = Sha256::new();
    hasher.update(record.settings.config.base_instructions().as_bytes());
    hasher.update(content.as_bytes());
    ConversationItem::CanonicalInitialContext {
        digest: hasher.finalize().into(),
        content,
    }
}

pub(super) fn canonical_context_digest(item: &ConversationItem) -> [u8; 32] {
    match item {
        ConversationItem::CanonicalInitialContext { digest, .. } => *digest,
        // Every caller passes the plan's item, built by
        // `canonical_initial_context`, which returns only this variant.
        _ => unreachable!("canonical context helper returned the wrong item"),
    }
}
