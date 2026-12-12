//! The trajectory plugin receives displayable facts only. Keep provider
//! replay, opaque compactions and approval data on this side of the port.
mod compaction;
mod tools;
use super::AgentApplicationService;
use crate::trajectory::{
    RowKind, RowStatus, TrajectoryDetail, TrajectoryDetailRequest, TrajectoryKey, TrajectoryPage,
    TrajectoryPageRequest, TrajectoryRow,
};
use crate::{AgentError, AgentHistorySortDirection, ConversationItem};
use hanafubuki_agent_kernel::{AgentHistoryItem, AgentService};
use hanafubuki_agent_plugin_trajectory::{
    Fact, Facts, TrajectoryReadPort, TrajectoryService, TRAJECTORY_PLUGIN,
};
use std::sync::Arc;

impl AgentApplicationService {
    /// A snapshot for discovery. Queries still resolve the live service.
    pub fn trajectory_available(&self) -> bool {
        self.host
            .service::<TrajectoryService>(TRAJECTORY_PLUGIN)
            .is_ok()
    }

    pub async fn trajectory_page(
        &self,
        request: TrajectoryPageRequest,
    ) -> Result<TrajectoryPage, AgentError> {
        self.feature(
            TRAJECTORY_PLUGIN,
            |service: Arc<TrajectoryService>| async move { service.page(request).await },
        )
        .await
    }

    pub async fn trajectory_detail(
        &self,
        request: TrajectoryDetailRequest,
    ) -> Result<TrajectoryDetail, AgentError> {
        self.feature(
            TRAJECTORY_PLUGIN,
            |service: Arc<TrajectoryService>| async move { service.detail(request).await },
        )
        .await
    }
}

pub(super) struct Reader(pub(super) AgentService);

impl TrajectoryReadPort for Reader {
    fn image(
        &self,
        id: crate::AgentSessionId,
        image: &hanafubuki_agent_kernel::AgentImageAttachmentRef,
    ) -> Result<String, AgentError> {
        let bytes = self.0.read_image_attachment(id, image)?;
        crate::attachments::bounded_preview(&bytes)
            .map(|p| p.data_url)
            .map_err(AgentError::InvalidInput)
    }

    fn tool(
        &self,
        request: &TrajectoryPageRequest,
        entry: &mut Fact,
    ) -> Result<Option<crate::AgentToolCallDisplay>, AgentError> {
        self.tool_detail(request, entry)
    }

    fn read(
        &self,
        request: &TrajectoryPageRequest,
        selected: Option<TrajectoryKey>,
    ) -> Result<Facts, AgentError> {
        let history = &request.history;
        let (side, live) = self.0.trajectory_state(history.session_id)?;
        let searching = selected.is_none()
            && request
                .search
                .as_ref()
                .is_some_and(|s| !s.trim().is_empty());
        if let Some(page) = self.0.read_record_page(request, side)? {
            let search = searching.then(|| {
                self.search_text(
                    page.records
                        .iter()
                        .flat_map(|r| r.items.iter().map(move |item| (r.header.step, item))),
                )
            });
            let mut entries = Vec::new();
            for record in page.records {
                self.record(record, &mut entries);
            }
            if let Some(search) = search {
                let mut anchored = request.clone();
                anchored.history.through_revision = Some(page.revision);
                anchored.end_ordinal = Some(page.end);
                self.attach_search(&anchored, &mut entries, search)?;
            }
            return Ok(Facts {
                revision: page.revision,
                end: Some(page.end),
                older: page.older,
                newer: page.newer,
                live,
                items_only: false,
                entries,
            });
        }
        let mut page = self.0.read_transcript_page(history.clone())?;
        if history.direction == AgentHistorySortDirection::Descending {
            page.items.reverse();
        }
        if side {
            page.items
                .retain(|i| i.source_session_id == history.session_id);
        }
        let search =
            searching.then(|| self.search_text(page.items.iter().map(|item| (None, item))));
        let mut entries: Vec<_> = page
            .items
            .into_iter()
            .filter_map(|item| {
                let key = TrajectoryKey {
                    source: item.source_session_id,
                    ordinal: item.logical_order,
                    position: 0,
                };
                self.present(item, key)
            })
            .collect();
        if let Some(search) = search {
            let mut anchored = request.clone();
            anchored.history.through_revision = Some(page.through_revision);
            self.attach_search(&anchored, &mut entries, search)?;
        }
        Ok(Facts {
            revision: page.through_revision,
            end: None,
            older: page.older_cursor,
            newer: page.newer_cursor,
            live,
            items_only: true,
            entries,
        })
    }
}

impl Reader {
    fn record(&self, record: crate::trajectory::records::Record, entries: &mut Vec<Fact>) {
        let key = |position| TrajectoryKey {
            source: record.source,
            ordinal: record.ordinal,
            position,
        };
        let mut samples = Vec::new();
        let mut tools = std::collections::HashMap::new();
        let mut transition = record.header.compaction;
        let mut phases = Vec::new();
        for entry in record.measurements {
            match entry {
                crate::trajectory::Measurement::Admission(decision) => {
                    if let Some(info) = transition.as_mut() {
                        info.decision = Some(decision);
                    }
                }
                crate::trajectory::Measurement::CompactionElapsed(ms) => {
                    if let Some(info) = transition.as_mut() {
                        info.elapsed_ms = Some(ms);
                    }
                }
                crate::trajectory::Measurement::Compaction(info) => phases.push(info),
                crate::trajectory::Measurement::Request(sample) => samples.push(sample),
                crate::trajectory::Measurement::Tool(tool) => {
                    tools.insert(tool.call_id.clone(), tool);
                }
            }
        }
        if let Some(legacy) = record.header.response {
            if !samples.iter().any(|r| {
                r.turn == legacy.turn
                    && r.step == legacy.step
                    && matches!(r.status, Some(RowStatus::Completed | RowStatus::Incomplete))
            }) {
                samples.push(Box::new(legacy));
            }
        }
        let mut installed = None;
        if let Some(info) = transition {
            if info.stage == crate::trajectory::CompactionStage::Installed
                && record
                    .items
                    .iter()
                    .any(|i| matches!(i.content, ConversationItem::CompactionSummary { .. }))
            {
                installed = Some(info);
            } else {
                phases.push(info);
            }
        }
        let sample_count = samples.len();
        let item_offset = sample_count + phases.len();
        for (position, sample) in samples.into_iter().enumerate() {
            let mut row = TrajectoryRow::new(
                key(position),
                Some(sample.turn),
                RowKind::Request,
                format!("Step {}", sample.step),
            );
            row.step = Some(sample.step);
            row.status = sample.status.or(Some(RowStatus::Completed));
            row.started_ms = sample.started_ms;
            row.elapsed_ms = sample.elapsed_ms;
            row.request = Some(sample);
            entries.push(Fact {
                row,
                input: String::new(),
                output: String::new(),
            });
        }
        for (position, info) in phases.into_iter().enumerate() {
            let mut row = TrajectoryRow::new(
                key(sample_count + position),
                info.turn,
                RowKind::Compaction,
                "",
            );
            compaction::describe(&mut row, info);
            entries.push(Fact {
                row,
                input: String::new(),
                output: String::new(),
            });
        }
        let last = record.items.len() + item_offset;
        for (i, item) in record.items.into_iter().enumerate() {
            let key = key(i + item_offset);
            if let Some(mut entry) = self.present(item, key) {
                if matches!(
                    entry.row.kind,
                    RowKind::Tool | RowKind::Result | RowKind::Selection | RowKind::Permission
                ) {
                    entry.row.step = record.header.step;
                }
                if let Some(terminal) = entry
                    .row
                    .terminal_id
                    .filter(|_| entry.row.kind == RowKind::Tool)
                {
                    entry.row.terminal_origin = record
                        .header
                        .terminal_origins
                        .iter()
                        .find(|(id, _)| *id == terminal)
                        .map(|(_, call)| call.clone());
                }
                if entry.row.kind == RowKind::Turn {
                    entry.row.started_ms = record
                        .header
                        .turn_started
                        .filter(|(id, _)| Some(*id) == entry.row.turn)
                        .map(|(_, at)| at);
                }
                if entry.row.kind == RowKind::Compaction {
                    if let Some(info) = installed.take() {
                        compaction::describe(&mut entry.row, info);
                    }
                }
                if entry.row.kind == RowKind::Result {
                    if let Some(tool) = entry.row.call_id.as_ref().and_then(|id| tools.remove(id)) {
                        entry.row.status = Some(tool.status);
                        entry.row.step = Some(tool.step);
                        entry.row.started_ms = Some(tool.started_ms);
                        entry.row.elapsed_ms = Some(tool.elapsed_ms);
                        entry.row.tool = Some(tool);
                    } else if record.header.ended.is_some() {
                        entry.row.status = Some(RowStatus::Interrupted);
                    }
                }
                entries.push(entry);
            }
        }
        if let Some((turn, phase, timing)) = record.header.ended {
            let mut row = TrajectoryRow::new(
                key(last),
                Some(turn),
                RowKind::TurnEnd,
                format!("{phase:?}"),
            );
            row.status = Some(match phase {
                crate::AgentTurnPhase::Completed => RowStatus::Completed,
                crate::AgentTurnPhase::Cancelled => RowStatus::Cancelled,
                crate::AgentTurnPhase::Failed => RowStatus::Failed,
                _ => RowStatus::Interrupted,
            });
            row.timing = timing;
            entries.push(Fact {
                row,
                input: String::new(),
                output: String::new(),
            });
        }
    }

    fn present(&self, item: AgentHistoryItem, key: TrajectoryKey) -> Option<Fact> {
        let mut input = String::new();
        let mut output = String::new();
        let mut row = TrajectoryRow::new(key, item.turn_id, RowKind::Unknown, "");
        row.item_id = Some(item.item_id);
        row.images = item.content.image_attachments().to_vec();
        row.timing = item.timing;
        let (kind, label) = match item.content {
            ConversationItem::TurnStart { turn_id } => {
                row.turn = Some(turn_id);
                (RowKind::Turn, format!("Turn {}", turn_id.value()))
            }
            ConversationItem::UserMessage { text, .. } => {
                input = text;
                (RowKind::User, "User".into())
            }
            ConversationItem::SteeringMessage { text, .. } => {
                input = text;
                (RowKind::Steering, "Steering".into())
            }
            ConversationItem::AssistantMessage {
                text,
                sampling_step,
                proposed_plan,
                ..
            } => {
                row.step = Some(sampling_step);
                output = text;
                if let Some(plan) = proposed_plan {
                    output.push_str("\n\n");
                    output.push_str(&plan.text);
                }
                (RowKind::Assistant, "Assistant".into())
            }
            ConversationItem::Reasoning {
                text,
                sampling_step,
                duration_millis,
                truncated,
                replay,
            } => {
                if replay.is_some_and(|r| r.is_part_layout()) {
                    return None;
                }
                row.step = Some(sampling_step);
                row.truncated = truncated;
                row.elapsed_ms = Some(duration_millis);
                output = text;
                (RowKind::Reasoning, "Thought".into())
            }
            ConversationItem::CanonicalInitialContext { content, .. } => {
                input = content;
                (RowKind::Prompt, "Initial context".into())
            }
            ConversationItem::PromptContext { kind, content, .. } => {
                input = content.unwrap_or_else(|| "Withdrawn".into());
                (RowKind::Prompt, kind)
            }
            ConversationItem::WorldStateUpdate { updates } => {
                input = serde_json::to_string_pretty(&updates).unwrap_or_default();
                (RowKind::World, "World state".into())
            }
            ConversationItem::SkillContext { name, content, .. } => {
                input = content;
                (RowKind::Skill, name)
            }
            ConversationItem::ContinuationContext { content, .. } => {
                input = content;
                (RowKind::Prompt, "Continuation".into())
            }
            ConversationItem::ToolCall {
                call_id,
                namespace,
                name,
                arguments,
                provider_id,
                ..
            } => {
                row.provider = Some(provider_id.as_str().to_string());
                if namespace.is_none()
                    && matches!(name.as_str(), "write_stdin" | "resize_execution")
                {
                    row.terminal_id = arguments
                        .get("session_id")
                        .and_then(|v| v.as_u64().or_else(|| v.as_str()?.parse().ok()));
                }
                row.call_id = Some(call_id);
                let display =
                    self.0
                        .present_transcript_call(namespace.as_deref(), &name, &arguments, None);
                input = display.subject.unwrap_or_default();
                (
                    RowKind::Tool,
                    crate::flattened_tool_call_name(namespace.as_deref(), &name).into_owned(),
                )
            }
            ConversationItem::ToolOutput {
                call_id,
                output: result,
                truncation,
                ..
            } => {
                row.status = Some(if result.is_error {
                    RowStatus::Failed
                } else {
                    RowStatus::Completed
                });
                row.call_id = Some(call_id);
                row.truncated = truncation.is_some();
                if let Some(data) = hanafubuki_agent_contracts::structured_output(&result) {
                    if data.get("type").and_then(|v| v.as_str()) == Some("unified_exec") {
                        row.terminal_id = data.get("sessionId").and_then(|v| v.as_u64());
                        row.terminal_exit_code = data
                            .get("exitCode")
                            .and_then(|v| v.as_i64())
                            .and_then(|code| i32::try_from(code).ok());
                        row.truncated |= data
                            .get("truncated")
                            .and_then(|v| v.as_bool())
                            .unwrap_or(false);
                    }
                    row.child_session = data
                        .get("agent_id")
                        .and_then(|v| v.as_str())
                        .and_then(|v| v.parse().ok());
                }
                (RowKind::Result, "Tool result".into())
            }
            ConversationItem::ToolSelection { call_id, tools } => {
                row.call_id = Some(call_id);
                output = serde_json::to_string_pretty(&tools).unwrap_or_default();
                (RowKind::Selection, "Selected tools".into())
            }
            ConversationItem::PermissionReview {
                call_id,
                status,
                started_at,
                completed_at,
                ..
            } => {
                use crate::PermissionReviewStatus;
                row.call_id = Some(call_id);
                row.started_ms = Some(started_at);
                row.elapsed_ms = completed_at.and_then(|at| at.checked_sub(started_at));
                row.status = Some(match status {
                    PermissionReviewStatus::Reviewing => RowStatus::Waiting,
                    PermissionReviewStatus::Approved => RowStatus::Completed,
                    PermissionReviewStatus::Denied => RowStatus::Rejected,
                    PermissionReviewStatus::Failed | PermissionReviewStatus::TimedOut => {
                        RowStatus::Failed
                    }
                    PermissionReviewStatus::Aborted => RowStatus::Interrupted,
                });
                (RowKind::Permission, format!("Review {status:?}"))
            }
            ConversationItem::UserShellCommand {
                call_id,
                command,
                output: text,
                exit_code,
                duration_millis,
                truncated,
                ..
            } => {
                row.call_id = Some(call_id);
                input = command;
                output = text;
                row.truncated = truncated;
                row.elapsed_ms =
                    (exit_code.is_some() || duration_millis > 0).then_some(duration_millis);
                row.status = Some(match exit_code {
                    Some(0) => RowStatus::Completed,
                    Some(_) => RowStatus::Failed,
                    None if row.timing.turn_completed_at_millis.is_some() => RowStatus::Interrupted,
                    None => RowStatus::Running,
                });
                (RowKind::Shell, "Shell".into())
            }
            ConversationItem::WakeEvents { events } => {
                input = events
                    .iter()
                    .map(|e| e.source.summary())
                    .collect::<Vec<_>>()
                    .join("\n");
                (RowKind::Wake, "Background updates".into())
            }
            ConversationItem::CompactionSummary { summary, .. } => {
                output = summary;
                (RowKind::Compaction, "Context compacted".into())
            }
            ConversationItem::ProviderCompaction { .. } => {
                (RowKind::Compaction, "Provider compaction (opaque)".into())
            }
        };
        row.label = label;
        row.kind = kind;
        Some(Fact { row, input, output })
    }
}
