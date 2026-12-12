use super::*;

pub(in crate::service) fn validate_history_append(
    record: &SessionRecord,
    items: &[ConversationItem],
    limits: AgentHardLimits,
) -> Result<(), AgentError> {
    let pending = record
        .runtime
        .turn
        .as_ref()
        .and_then(|t| t.shell_results.as_deref())
        .unwrap_or_default();
    let item_count = record
        .conversation
        .history
        .len()
        .saturating_add(pending.len())
        .saturating_add(items.len());
    if let Some(limit) = limits.maximum_history_items {
        enforce_size("history items", item_count, limit)?;
    }
    let appended_bytes = items.iter().chain(pending).fold(0usize, |total, item| {
        total.saturating_add(item.retained_bytes())
    });
    let history_bytes = record
        .conversation
        .history_bytes
        .saturating_add(appended_bytes);
    enforce_size("history bytes", history_bytes, limits.maximum_history_bytes)?;
    let mut combined = record
        .conversation
        .history
        .iter()
        .map(|item| &item.content)
        .collect::<Vec<_>>();
    combined.extend(items.iter());
    validate_turn_boundary_refs(&combined)?;
    Ok(())
}

pub(in crate::service) fn validate_persisted_history(
    history: &[ConversationItem],
    config: &AgentSessionConfig,
    limits: AgentHardLimits,
) -> Result<(), AgentError> {
    if let Some(limit) = limits.maximum_history_items {
        enforce_size("history items", history.len(), limit)?;
    }
    validate_turn_boundaries(history)?;
    validate_skill_context_groups(history)?;
    validate_world_state_history(history)?;
    let history_bytes = history.iter().try_fold(0usize, |total, item| {
        match item {
            ConversationItem::CanonicalInitialContext { digest, content } => {
                enforce_size(
                    "canonical initial context bytes",
                    content.len(),
                    limits.maximum_history_bytes,
                )?;
                let mut hasher = Sha256::new();
                hasher.update(config.base_instructions().as_bytes());
                hasher.update(content.as_bytes());
                if digest != &<[u8; 32]>::from(hasher.finalize()) {
                    return Err(AgentError::Persistence(
                        "canonical initial context digest does not match its content".to_string(),
                    ));
                }
            }
            ConversationItem::ToolCall {
                call_id,
                namespace,
                name,
                ..
            } => {
                validate_bounded_identifier(call_id)?;
                validate_bounded_identifier(name)?;
                if let Some(namespace) = namespace {
                    validate_bounded_identifier(namespace)?;
                }
            }
            ConversationItem::ToolOutput { call_id, .. } => {
                validate_bounded_identifier(call_id)?;
            }
            ConversationItem::AssistantMessage {
                text,
                model_text,
                proposed_plan,
                ..
            } => match model_text {
                Some(canonical) => {
                    if canonical == text {
                        return Err(AgentError::Persistence(
                            "assistant model text must be omitted when it equals visible text"
                                .to_string(),
                        ));
                    }
                    let mut projection =
                        crate::service::plan_output::PlanOutputProjection::default();
                    projection.push_str(canonical);
                    projection.finish();
                    if projection.visible_text() != text
                        || projection.proposed_plan()
                            != proposed_plan.as_ref().map(|plan| plan.text.as_str())
                    {
                        return Err(AgentError::Persistence(
                            "assistant plan projection does not match canonical model text"
                                .to_string(),
                        ));
                    }
                }
                None if proposed_plan.is_some() => {
                    return Err(AgentError::Persistence(
                        "assistant plan requires distinct canonical model text".to_string(),
                    ));
                }
                None => {}
            },
            ConversationItem::PermissionReview {
                review_id,
                call_id,
                action_summary,
                status,
                assessment,
                completed_at,
                ..
            } => {
                validate_bounded_identifier(review_id)?;
                validate_bounded_identifier(call_id)?;
                enforce_size("permission review summary", action_summary.len(), 2 * 1024)?;
                validate_permission_review_state(*status, assessment.as_ref(), *completed_at)?;
            }
            ConversationItem::UserShellCommand { call_id, .. } => {
                validate_bounded_identifier(call_id)?;
            }
            ConversationItem::TurnStart { .. }
            | ConversationItem::WorldStateUpdate { .. }
            | ConversationItem::PromptContext { .. }
            | ConversationItem::SkillContext { .. }
            | ConversationItem::UserMessage { .. }
            | ConversationItem::Reasoning { .. }
            | ConversationItem::SteeringMessage { .. }
            | ConversationItem::ToolSelection { .. }
            | ConversationItem::ContinuationContext { .. }
            | ConversationItem::CompactionSummary { .. }
            | ConversationItem::ProviderCompaction { .. }
            | ConversationItem::WakeEvents { .. } => {}
        }
        Ok::<_, AgentError>(total.saturating_add(item.retained_bytes()))
    })?;
    enforce_size("history bytes", history_bytes, limits.maximum_history_bytes)?;
    Ok(())
}

fn validate_world_state_history(history: &[ConversationItem]) -> Result<(), AgentError> {
    let mut state = BTreeMap::new();
    for item in history {
        let ConversationItem::WorldStateUpdate { updates } = item else {
            continue;
        };
        // One update replaces every section of the new state and removes
        // every one of the old, so it can name up to twice the sections.
        if updates.is_empty() || updates.len() > 2 * MAXIMUM_AGENT_WORLD_STATE_SECTIONS {
            return Err(AgentError::Persistence(
                "Agent history contains an invalid world-state update count".to_string(),
            ));
        }
        let mut kinds = BTreeSet::new();
        for update in updates {
            let kind = match update {
                AgentWorldStateUpdate::Replace {
                    kind,
                    version,
                    content,
                } => {
                    if *kind == ContextSectionKind::TOOL_CATALOG_OMISSIONS
                        || content.trim().is_empty()
                        || content.len() > MAXIMUM_AGENT_WORLD_STATE_SECTION_BYTES
                        || AgentWorldStateSection::new(kind.clone(), content.clone()).version
                            != *version
                    {
                        return Err(AgentError::Persistence(
                            "Agent history contains an invalid world-state replacement".to_string(),
                        ));
                    }
                    state.insert(kind.clone(), *version);
                    kind
                }
                AgentWorldStateUpdate::Remove {
                    kind,
                    previous_version,
                } => {
                    if state.get(kind) != Some(previous_version) {
                        return Err(AgentError::Persistence(
                            "Agent history contains a stale world-state removal".to_string(),
                        ));
                    }
                    state.remove(kind);
                    kind
                }
            };
            if !kinds.insert(kind) {
                return Err(AgentError::Persistence(
                    "Agent history contains duplicate world-state section updates".to_string(),
                ));
            }
        }
    }
    Ok(())
}

pub(in crate::service) fn validate_permission_review_state(
    status: PermissionReviewStatus,
    assessment: Option<&PermissionAssessment>,
    completed_at: Option<u64>,
) -> Result<(), AgentError> {
    let valid = match status {
        PermissionReviewStatus::Reviewing => assessment.is_none() && completed_at.is_none(),
        PermissionReviewStatus::Approved => {
            completed_at.is_some()
                && assessment
                    .is_some_and(|value| value.outcome == PermissionAssessmentOutcome::Allow)
        }
        PermissionReviewStatus::Denied => {
            completed_at.is_some()
                && assessment
                    .is_some_and(|value| value.outcome == PermissionAssessmentOutcome::Deny)
        }
        PermissionReviewStatus::TimedOut
        | PermissionReviewStatus::Failed
        | PermissionReviewStatus::Aborted => assessment.is_none() && completed_at.is_some(),
    };
    if valid {
        Ok(())
    } else {
        Err(AgentError::Protocol(
            "permission review status, assessment, and completion time are inconsistent"
                .to_string(),
        ))
    }
}

pub(in crate::service) fn validate_persisted_message_state(
    runtime: &PersistedAgentRuntimeState,
    history: &[AgentHistoryItem],
    store: &dyn crate::AgentHistoryStore,
) -> Result<(), AgentError> {
    let session_id = runtime.id;
    let next_message_id = runtime.next_message_id;
    let mut message_ids = HashSet::new();
    let mut maximum_message_id = 0u64;
    for item in history {
        if let ConversationItem::AssistantMessage { message_id, .. } = &item.content {
            if !message_ids.insert(*message_id) {
                return Err(AgentError::Persistence(format!(
                    "Agent session {} contains duplicate assistant message id {}",
                    session_id, message_id
                )));
            }
            maximum_message_id = maximum_message_id.max(message_id.value());
        }
    }
    if next_message_id == 0 || next_message_id <= maximum_message_id {
        return Err(AgentError::Persistence(format!(
            "Agent session {} has an invalid next assistant message id",
            session_id
        )));
    }

    let Some(turn) = runtime.turn.as_ref() else {
        return Ok(());
    };
    turn.reasoning.validate().map_err(|error| {
        AgentError::Persistence(format!(
            "Agent session {} has an invalid reasoning checkpoint: {}",
            session_id, error
        ))
    })?;
    if turn.reasoning.snapshot().sampling_step > turn.sampling_step {
        return Err(AgentError::Persistence(format!(
            "Agent session {} has reasoning from a future sampling step",
            session_id
        )));
    }
    let terminal_reason_valid = match turn.phase {
        AgentTurnPhase::Completed => turn.terminal_reason.is_none(),
        AgentTurnPhase::Cancelled | AgentTurnPhase::Failed | AgentTurnPhase::Interrupted => {
            turn.terminal_reason.is_some()
        }
        AgentTurnPhase::Sampling
        | AgentTurnPhase::RunningTools
        | AgentTurnPhase::WaitingForUserInput => turn.terminal_reason.is_none(),
    };
    if !terminal_reason_valid {
        return Err(AgentError::Persistence(format!(
            "Agent session {} has an inconsistent turn terminal reason",
            session_id
        )));
    }
    if turn.phase != AgentTurnPhase::Completed {
        return if turn.final_answer_message_id.is_some() {
            Err(AgentError::Persistence(format!(
                "Agent session {session_id} has a final answer reference on a non-completed turn"
            )))
        } else {
            Ok(())
        };
    }
    let shell_call = turn
        .final_answer_message_id
        .is_none()
        .then(|| crate::service::tool_execution::user_shell_call_id(turn.id));
    let completes_turn = |item: &AgentHistoryItem| {
        if item.source_session_id != session_id || item.turn_id != Some(turn.id) {
            return false;
        }
        match &item.content {
            ConversationItem::AssistantMessage {
                message_id,
                phase: None | Some(AgentMessagePhase::FinalAnswer),
                ..
            } => turn.final_answer_message_id == Some(*message_id),
            ConversationItem::UserShellCommand { call_id, .. } => {
                turn.sampling_step == 0 && shell_call.as_ref() == Some(call_id)
            }
            _ => false,
        }
    };
    if history.iter().any(completes_turn) {
        return Ok(());
    }
    // Compaction may remove the shell command or final answer from the model window.
    if matches!(
        runtime.model_context_boundary,
        crate::AgentModelContextBoundary::Compacted { .. }
    ) && turn
        .final_answer_message_id
        .is_none_or(|id| id.value() < next_message_id)
    {
        let mut cursor = None;
        loop {
            let page = store
                .list_turn_items_page(crate::AgentTurnPageRequest {
                    session_id,
                    turn_id: turn.id,
                    page_size: crate::AGENT_TRANSCRIPT_PAGE_SIZE_MAX,
                    direction: crate::AgentHistorySortDirection::Descending,
                    through_revision: Some(runtime.revision),
                    cursor,
                })
                .map_err(history_store_error)?;
            if page.items.iter().any(completes_turn) {
                return Ok(());
            }
            cursor = page.older_cursor;
            if cursor.is_none() {
                break;
            }
        }
    }
    Err(AgentError::Persistence(match turn.final_answer_message_id {
        Some(id) => format!("Agent session {session_id} has a dangling final answer message id {id}"),
        None => format!("Agent session {session_id} completed without a final answer message id or standalone shell command"),
    }))
}

pub(super) fn validate_turn_boundaries(history: &[ConversationItem]) -> Result<(), AgentError> {
    validate_turn_boundary_refs(&history.iter().collect::<Vec<_>>())
}

fn validate_turn_boundary_refs(history: &[&ConversationItem]) -> Result<(), AgentError> {
    if history.is_empty() {
        return Ok(());
    }
    let first_turn = history
        .iter()
        .position(|item| matches!(**item, ConversationItem::TurnStart { .. }));
    if first_turn != Some(0) {
        // A mid-turn install has no TurnStart until the next turn. Its
        // continued reasoning, calls and results belong to this prefix too.
        let prefix_end = first_turn.unwrap_or(history.len());
        if prefix_end == 0
            || history[..prefix_end].iter().any(|item| {
                !matches!(
                    **item,
                    ConversationItem::CanonicalInitialContext { .. }
                        | ConversationItem::WorldStateUpdate { .. }
                        | ConversationItem::PromptContext { .. }
                        | ConversationItem::SkillContext { .. }
                        | ConversationItem::UserMessage { .. }
                        | ConversationItem::AssistantMessage { .. }
                        | ConversationItem::Reasoning { .. }
                        | ConversationItem::ToolCall { .. }
                        | ConversationItem::ToolOutput { .. }
                        | ConversationItem::ToolSelection { .. }
                        | ConversationItem::PermissionReview { .. }
                        | ConversationItem::SteeringMessage { .. }
                        | ConversationItem::ContinuationContext { .. }
                        | ConversationItem::WakeEvents { .. }
                        | ConversationItem::CompactionSummary { .. }
                        | ConversationItem::ProviderCompaction { .. }
                )
            })
            || !history[..prefix_end].iter().any(|item| {
                matches!(
                    **item,
                    ConversationItem::CompactionSummary { .. }
                        | ConversationItem::ProviderCompaction { .. }
                )
            })
        {
            return Err(AgentError::Persistence(
                "Agent history contains an invalid compacted model prefix".to_string(),
            ));
        }
        if prefix_end == history.len() {
            return Ok(());
        }
        return validate_turn_boundary_refs(&history[prefix_end..]);
    }
    let mut turn_ids = HashSet::new();
    let mut has_turn = false;
    let mut awaiting_user = false;
    // The turn's opening items carry wake events: they open it when no user
    // message follows (a wake turn).
    let mut woken = false;
    let mut initial_world_state = false;
    for (index, item) in history.iter().enumerate() {
        match *item {
            ConversationItem::TurnStart { turn_id } => {
                if (awaiting_user && !woken) || !turn_ids.insert(*turn_id) {
                    return Err(AgentError::Persistence(
                        "Agent history contains an invalid or duplicate turn boundary".to_string(),
                    ));
                }
                has_turn = true;
                awaiting_user = true;
                woken = false;
                initial_world_state = false;
            }
            ConversationItem::WakeEvents { .. } if has_turn && awaiting_user => woken = true,
            ConversationItem::WorldStateUpdate { .. } if has_turn && awaiting_user => {
                if initial_world_state {
                    return Err(AgentError::Persistence(
                        "Agent history contains duplicate initial world-state updates".to_string(),
                    ));
                }
                initial_world_state = true;
            }
            ConversationItem::WorldStateUpdate { .. } if has_turn => {}
            ConversationItem::SkillContext { .. } if has_turn && awaiting_user => {}
            ConversationItem::SkillContext { .. }
                if has_turn && skill_context_follows_tool_output(history, index) => {}
            // A `!command`'s turn opens with what the person ran.
            ConversationItem::UserMessage { .. } | ConversationItem::UserShellCommand { .. }
                if has_turn && awaiting_user =>
            {
                awaiting_user = false;
            }
            ConversationItem::UserShellCommand { .. } if has_turn => {}
            ConversationItem::CompactionSummary { .. }
            | ConversationItem::ProviderCompaction { .. }
            | ConversationItem::SkillContext { .. }
            | ConversationItem::UserMessage { .. }
            | ConversationItem::UserShellCommand { .. } => {
                return Err(AgentError::Persistence(
                    "Agent history contains an item outside its turn boundary".to_string(),
                ));
            }
            _ if !has_turn || (awaiting_user && !woken) => {
                return Err(AgentError::Persistence(
                    "Agent history contains an incomplete turn boundary".to_string(),
                ));
            }
            _ => awaiting_user = false,
        }
    }
    if awaiting_user && !woken {
        return Err(AgentError::Persistence(
            "Agent history ends with an incomplete turn boundary".to_string(),
        ));
    }
    Ok(())
}
