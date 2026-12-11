//! Transcript projections built by the presenters registered in the serving runtime.
use super::AgentApplicationService;
use crate::{
    AgentError, AgentRevision, AgentSessionId, AgentToolCallDisplay, AgentTranscriptPage,
    AgentTurnId, ConversationItem,
};
use std::collections::HashMap;

pub use hanafubuki_agent_client_types::{
    AgentPresentedPage, AgentTranscriptEntry, AgentTranscriptReview,
};

impl AgentApplicationService {
    /// Render a descending history page in reading order. A call belongs to
    /// the page containing its invocation, even if its output is on a newer page.
    pub fn present_transcript_page(
        &self,
        session_id: AgentSessionId,
        mut page: AgentTranscriptPage,
        side: bool,
        older: bool,
    ) -> Result<AgentPresentedPage, AgentError> {
        if side {
            if let Some(boundary) = page
                .items
                .iter()
                .position(|item| item.source_session_id != session_id)
            {
                page.items.truncate(boundary);
                page.older_cursor = None;
            }
        }
        let mut transcript = Vec::new();
        let mut outputs = HashMap::new();
        for item in &page.items {
            if let ConversationItem::ToolOutput {
                call_id,
                output,
                display_metadata,
                images,
                ..
            } = &item.content
            {
                outputs.insert(
                    (item.source_session_id, item.turn_id, call_id.as_str()),
                    (output, display_metadata, images),
                );
            }
        }
        for item in page.items.iter().rev() {
            let item_id = item.item_id.value();
            let turn = item
                .turn_id
                .map(|turn| (item.source_session_id.value(), turn.value()));
            if let Some((source, turn)) = turn.filter(|_| item.timing != Default::default()) {
                transcript.push(AgentTranscriptEntry::TurnTiming {
                    source,
                    turn,
                    timing: item.timing,
                });
            }
            match &item.content {
                ConversationItem::UserMessage { text, images } => {
                    transcript.push(AgentTranscriptEntry::User {
                        text: text.clone(),
                        images: images
                            .iter()
                            .map(|image| image.display_name.clone())
                            .collect(),
                        starts_turn: true,
                    })
                }
                ConversationItem::SteeringMessage { text, images, .. } => {
                    transcript.push(AgentTranscriptEntry::User {
                        text: text.clone(),
                        images: images
                            .iter()
                            .map(|image| image.display_name.clone())
                            .collect(),
                        starts_turn: false,
                    })
                }
                ConversationItem::Reasoning {
                    replay: Some(replay),
                    ..
                } if replay.is_part_layout() => {}
                ConversationItem::Reasoning {
                    text,
                    duration_millis,
                    truncated,
                    ..
                } => transcript.push(AgentTranscriptEntry::Reasoning {
                    turn,
                    item_id,
                    text: text.clone(),
                    duration_millis: *duration_millis,
                    truncated: *truncated,
                }),
                ConversationItem::AssistantMessage { .. } => {
                    present_assistant(&mut transcript, item, turn)
                }
                ConversationItem::ToolCall {
                    call_id,
                    namespace,
                    name,
                    arguments,
                    ..
                } => {
                    let committed =
                        outputs.get(&(item.source_session_id, item.turn_id, call_id.as_str()));
                    let (is_error, shown) = match committed {
                        Some((out, metadata, images)) => (
                            out.is_error,
                            self.core
                                .present_transcript_call(
                                    namespace.as_deref(),
                                    name,
                                    arguments,
                                    Some((out, metadata)),
                                )
                                .with_image_attachments(images),
                        ),
                        None => {
                            // A newer page may contain the output of an older page's call.
                            let saved = if older {
                                self.core.tool_display_at(
                                    session_id,
                                    Some(item.source_session_id),
                                    item.turn_id,
                                    call_id,
                                    Some(page.through_revision),
                                )?
                            } else {
                                None
                            };
                            saved.unwrap_or_else(|| {
                                (
                                    false,
                                    self.core.present_transcript_call(
                                        namespace.as_deref(),
                                        name,
                                        arguments,
                                        None,
                                    ),
                                )
                            })
                        }
                    };
                    transcript.push(AgentTranscriptEntry::Tool {
                        turn,
                        call_id: call_id.clone(),
                        name: crate::flattened_tool_call_name(namespace.as_deref(), name)
                            .into_owned(),
                        group: shown.group,
                        subject: shown.subject,
                        display: shown.display,
                        is_error,
                    });
                }
                ConversationItem::PermissionReview {
                    review_id,
                    action_summary,
                    status,
                    assessment,
                    started_at,
                    completed_at: Some(completed_at),
                    ..
                } => {
                    transcript.push(AgentTranscriptEntry::PermissionReview(
                        AgentTranscriptReview {
                            turn,
                            review_id: review_id.clone(),
                            action: action_summary.clone(),
                            status: *status,
                            rationale: assessment.as_ref().map(|value| value.rationale.clone()),
                            started_at: *started_at,
                            completed_at: *completed_at,
                        },
                    ));
                }
                ConversationItem::CompactionSummary { summary, .. } => {
                    transcript.push(AgentTranscriptEntry::Compacted {
                        turn,
                        item_id,
                        summary: summary.clone(),
                    })
                }
                ConversationItem::UserShellCommand { call_id, .. } => {
                    if let Some(display) =
                        hanafubuki_agent_kernel::user_shell_display(&item.content)
                    {
                        transcript.push(AgentTranscriptEntry::UserShellCommand {
                            turn,
                            call_id: call_id.clone(),
                            display,
                        });
                    }
                }
                ConversationItem::WakeEvents { events } if !events.is_empty() => {
                    transcript.push(AgentTranscriptEntry::BackgroundUpdates {
                        turn,
                        summaries: events.iter().map(|event| event.source.summary()).collect(),
                    })
                }
                _ => {}
            }
        }
        Ok(AgentPresentedPage {
            items: transcript,
            older_cursor: page.older_cursor,
            through_revision: page.through_revision,
        })
    }

    pub fn tool_display_at(
        &self,
        session_id: AgentSessionId,
        turn_id: Option<AgentTurnId>,
        call_id: &str,
        through_revision: Option<AgentRevision>,
    ) -> Result<Option<(bool, AgentToolCallDisplay)>, AgentError> {
        self.core
            .tool_display_at(session_id, None, turn_id, call_id, through_revision)
    }
}

fn present_assistant(
    transcript: &mut Vec<AgentTranscriptEntry>,
    item: &hanafubuki_agent_kernel::AgentHistoryItem,
    turn: Option<(u64, u64)>,
) {
    if let ConversationItem::AssistantMessage {
        text,
        proposed_plan,
        phase,
        message_id,
        ..
    } = &item.content
    {
        if let Some((source, turn)) =
            turn.filter(|_| item.turn_final_answer_message_id == Some(*message_id))
        {
            transcript.push(AgentTranscriptEntry::FinalAnswer {
                source,
                turn,
                message_id: Some(*message_id),
            });
        }
        if !text.trim().is_empty() {
            transcript.push(AgentTranscriptEntry::Assistant {
                text: text.clone(),
                turn,
                message_id: Some(*message_id),
                phase: *phase,
            });
        }
        if let Some(plan) = proposed_plan {
            transcript.push(AgentTranscriptEntry::Plan {
                text: plan.text.clone(),
                turn,
                message_id: Some(*message_id),
            });
        }
    }
}
