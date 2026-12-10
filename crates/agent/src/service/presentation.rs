//! Transcript projections built by the presenters registered in the serving runtime.
use super::AgentApplicationService;
use crate::{
    AgentError, AgentRevision, AgentSessionId, AgentToolCallDisplay, AgentToolDisplay,
    AgentTranscriptPage, AgentTurnId, ConversationItem, PermissionReviewStatus,
};
use std::collections::HashMap;

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentTranscriptReview {
    pub review_id: String,
    pub action: String,
    pub status: PermissionReviewStatus,
    pub rationale: Option<String>,
    pub started_at: u64,
    pub completed_at: u64,
}

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentPresentedPage {
    pub items: Vec<AgentTranscriptEntry>,
    pub older_cursor: Option<String>,
    pub through_revision: AgentRevision,
}
/// One entry of a reopened session's transcript.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(
    tag = "type",
    content = "value",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum AgentTranscriptEntry {
    /// A message the person sent, with its images' names.
    User {
        text: String,
        images: Vec<String>,
        /// Whether it started its turn, rather than arriving while one ran.
        starts_turn: bool,
    },
    /// What the model thought, as Markdown, and for how long.
    Reasoning {
        /// Its history item id, which names its entry.
        item_id: u64,
        text: String,
        duration_millis: u64,
        truncated: bool,
    },
    /// An assistant message's markdown.
    Assistant(String),
    /// A proposed plan's markdown.
    Plan(String),
    Tool {
        call_id: String,
        name: String,
        subject: Option<String>,
        is_error: bool,
        /// What its output shows; `None` without an output.
        display: Option<AgentToolDisplay>,
    },
    /// A command the person typed (`!command`) and what it did.
    UserShellCommand {
        call_id: String,
        display: AgentToolCallDisplay,
    },
    /// What the session's background work reported, one line per event.
    BackgroundUpdates(Vec<String>),
    PermissionReview(AgentTranscriptReview),
    Compacted {
        item_id: u64,
        summary: String,
    },
}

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
                    (item.turn_id, call_id.as_str()),
                    (output, display_metadata, images),
                );
            }
        }
        for item in page.items.iter().rev() {
            let item_id = item.item_id.value();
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
                    item_id,
                    text: text.clone(),
                    duration_millis: *duration_millis,
                    truncated: *truncated,
                }),
                ConversationItem::AssistantMessage {
                    text,
                    proposed_plan,
                    ..
                } => {
                    if !text.trim().is_empty() {
                        transcript.push(AgentTranscriptEntry::Assistant(text.clone()));
                    }
                    if let Some(plan) = proposed_plan {
                        transcript.push(AgentTranscriptEntry::Plan(plan.text.clone()));
                    }
                }
                ConversationItem::ToolCall {
                    call_id,
                    namespace,
                    name,
                    arguments,
                    ..
                } => {
                    let committed = outputs.get(&(item.turn_id, call_id.as_str()));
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
                                self.tool_display_at(
                                    session_id,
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
                        call_id: call_id.clone(),
                        name: crate::flattened_tool_call_name(namespace.as_deref(), name)
                            .into_owned(),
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
                        item_id,
                        summary: summary.clone(),
                    })
                }
                ConversationItem::UserShellCommand { call_id, .. } => {
                    if let Some(display) =
                        hanafubuki_agent_kernel::user_shell_display(&item.content)
                    {
                        transcript.push(AgentTranscriptEntry::UserShellCommand {
                            call_id: call_id.clone(),
                            display,
                        });
                    }
                }
                ConversationItem::WakeEvents { events } if !events.is_empty() => {
                    transcript.push(AgentTranscriptEntry::BackgroundUpdates(
                        events.iter().map(|event| event.source.summary()).collect(),
                    ))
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
            .tool_display_at(session_id, turn_id, call_id, through_revision)
    }
}
