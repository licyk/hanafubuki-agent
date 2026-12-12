//! The trajectory plugin receives displayable facts only. Keep provider
//! replay, opaque compactions and approval data on this side of the port.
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
    fn read(
        &self,
        request: &TrajectoryPageRequest,
        selected: Option<TrajectoryKey>,
    ) -> Result<Facts, AgentError> {
        let history = &request.history;
        let (side, live) = self.0.trajectory_state(history.session_id)?;
        if let Some(page) = self.0.read_record_page(request, side)? {
            let mut entries = Vec::new();
            for record in page.records {
                self.record(record, selected, &mut entries);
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
        let entries = page
            .items
            .into_iter()
            .filter_map(|item| {
                let key = TrajectoryKey {
                    source: item.source_session_id,
                    ordinal: item.logical_order,
                    position: 0,
                };
                self.present(item, key, selected == Some(key))
            })
            .collect();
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
    fn record(
        &self,
        record: crate::trajectory::records::Record,
        selected: Option<TrajectoryKey>,
        entries: &mut Vec<Fact>,
    ) {
        let key = |position| TrajectoryKey {
            source: record.source,
            ordinal: record.ordinal,
            position,
        };
        let mut samples: Vec<_> = record
            .measurements
            .into_iter()
            .map(|m| match m {
                crate::trajectory::Measurement::Request(sample) => sample,
            })
            .collect();
        if let Some(legacy) = record.header.response {
            if !samples.iter().any(|r| {
                r.turn == legacy.turn
                    && r.step == legacy.step
                    && matches!(r.status, Some(RowStatus::Completed | RowStatus::Incomplete))
            }) {
                samples.push(Box::new(legacy));
            }
        }
        let item_offset = samples.len();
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
        let last = record.items.len() + item_offset;
        for (i, item) in record.items.into_iter().enumerate() {
            let key = key(i + item_offset);
            if let Some(mut entry) = self.present(item, key, selected == Some(key)) {
                if matches!(
                    entry.row.kind,
                    RowKind::Tool | RowKind::Result | RowKind::Selection | RowKind::Permission
                ) {
                    entry.row.step = record.header.step;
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

    fn present(&self, item: AgentHistoryItem, key: TrajectoryKey, detail: bool) -> Option<Fact> {
        let mut input = String::new();
        let mut output = String::new();
        let mut row = TrajectoryRow::new(key, item.turn_id, RowKind::Unknown, "");
        row.item_id = Some(item.item_id);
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
                ..
            } => {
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
                if detail {
                    output = result
                        .content
                        .into_iter()
                        .filter_map(|c| match c {
                            hanafubuki_agent_kernel::ToolOutputContent::Text { text } => Some(text),
                            _ => None,
                        })
                        .collect::<Vec<_>>()
                        .join("\n");
                }
                (RowKind::Result, "Tool result".into())
            }
            ConversationItem::ToolSelection { call_id, tools } => {
                row.call_id = Some(call_id);
                output = serde_json::to_string_pretty(&tools).unwrap_or_default();
                (RowKind::Selection, "Selected tools".into())
            }
            ConversationItem::PermissionReview {
                call_id, status, ..
            } => {
                row.call_id = Some(call_id);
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
                row.elapsed_ms = Some(duration_millis);
                row.status = Some(if exit_code == Some(0) {
                    RowStatus::Completed
                } else {
                    RowStatus::Failed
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
