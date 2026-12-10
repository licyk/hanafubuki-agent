//! A session's committed history as the chat shows it: the transcript a
//! reopened session replays, and what a call that just finished shows (tool
//! events carry neither its output nor its arguments). A call is shown as
//! its tool's presenter says (`AgentToolCallDisplay`).

use std::collections::HashMap;

use hanafubuki_agent::{
    AgentHandle, AgentHistorySortDirection, AgentRevision, AgentSessionId, AgentSessionMode,
    AgentToolCallDisplay, AgentToolDisplay, AgentToolDisplayMetadata, AgentTranscriptPageRequest,
    AgentTurnId, ConversationItem,
};

use super::{AgentBridge, AgentReply, TurnUpdate};
use crate::app_event::{AppEvent, AppEventSender};

/// What the interface shows from now on: a reopened session, or no
/// session yet (at the start, after `/new`), which the next message creates.
#[derive(Debug)]
pub(crate) struct OpenedSession {
    pub(crate) running: Option<hanafubuki_agent::AgentTurnAccepted>,
    pub(crate) session_id: Option<AgentSessionId>,
    pub(crate) work: Option<super::WorkSnapshot>,
    /// The session's model; with none yet, the one it will get.
    pub(crate) model: String,
    pub(crate) mode: AgentSessionMode,
    /// Its latest transcript items, oldest first; empty for a new session.
    pub(crate) transcript: Vec<ReplayedItem>,
    /// Where the items left out begin, when older items were left out.
    pub(crate) older: Option<OlderTranscript>,
    /// With no session: what must be set up before the first message can
    /// run (`setup_needed`).
    pub(crate) setup_needed: super::SetupNeeded,
}

/// The page of a session's transcript before the ones read so far.
#[derive(Clone, Debug)]
pub(crate) struct OlderTranscript {
    pub(crate) session_id: AgentSessionId,
    pub(crate) cursor: String,
    pub(crate) side: bool,
    /// The revision the first page was read at, so later pages read the
    /// same history.
    pub(crate) through_revision: AgentRevision,
}

/// One entry of a reopened session's transcript.
#[derive(Debug)]
pub(crate) enum ReplayedItem {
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
    PermissionReview(super::WorkSnapshot),
    Compacted {
        item_id: u64,
        summary: String,
    },
}

/// The transcript items a person reads, oldest first, from a page of
/// `items` (with their history item ids) read latest first. A call's output
/// fills in its call; an output whose call is older than the page is left
/// out.
pub(crate) fn transcript(
    agent: &AgentHandle,
    items: Vec<(u64, ConversationItem)>,
) -> Vec<ReplayedItem> {
    let mut transcript = Vec::new();
    // Each call's name and arguments, which its output is shown with.
    let mut calls = HashMap::new();
    for (item_id, content) in items.into_iter().rev() {
        match content {
            ConversationItem::UserMessage { text, images } => transcript.push(ReplayedItem::User {
                text,
                images: images.into_iter().map(|image| image.display_name).collect(),
                starts_turn: true,
            }),
            ConversationItem::SteeringMessage { text, images, .. } => {
                transcript.push(ReplayedItem::User {
                    text,
                    images: images.into_iter().map(|image| image.display_name).collect(),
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
            } => transcript.push(ReplayedItem::Reasoning {
                item_id,
                text,
                duration_millis,
                truncated,
            }),
            ConversationItem::AssistantMessage {
                text,
                proposed_plan,
                ..
            } => {
                if !text.trim().is_empty() {
                    transcript.push(ReplayedItem::Assistant(text));
                }
                if let Some(plan) = proposed_plan {
                    transcript.push(ReplayedItem::Plan(plan.text));
                }
            }
            ConversationItem::ToolCall {
                call_id,
                namespace,
                name,
                arguments,
                ..
            } => {
                let shown = agent.present_tool_call(namespace.as_deref(), &name, &arguments, None);
                let tool = hanafubuki_agent::flattened_tool_call_name(namespace.as_deref(), &name);
                transcript.push(ReplayedItem::Tool {
                    call_id: call_id.clone(),
                    subject: command_script(&tool, &arguments)
                        .map(str::to_owned)
                        .or(shown.subject),
                    name: tool.into_owned(),
                    is_error: false,
                    display: None,
                });
                calls.insert(call_id, (namespace, name, arguments));
            }
            ConversationItem::ToolOutput {
                call_id,
                output,
                display_metadata,
                images,
                ..
            } => {
                let Some((namespace, name, arguments)) = calls.get(&call_id) else {
                    continue;
                };
                let shown = agent
                    .present_tool_call(
                        namespace.as_deref(),
                        name,
                        arguments,
                        Some((&output, &display_metadata)),
                    )
                    .with_image_attachments(&images);
                let entry = transcript.iter_mut().rev().find_map(|entry| match entry {
                    ReplayedItem::Tool {
                        call_id: id,
                        is_error,
                        display,
                        ..
                    } if *id == call_id => Some((is_error, display)),
                    _ => None,
                });
                if let Some((is_error, display)) = entry {
                    *is_error = output.is_error;
                    *display = shown.display;
                }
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
                transcript.push(ReplayedItem::PermissionReview(super::WorkSnapshot::review(
                    review_id,
                    action_summary,
                    status,
                    assessment.map(|value| value.rationale),
                    started_at,
                    Some(completed_at),
                )));
            }
            ConversationItem::CompactionSummary { summary, .. } => {
                transcript.push(ReplayedItem::Compacted { item_id, summary })
            }
            ConversationItem::UserShellCommand {
                call_id,
                command,
                cwd,
                exit_code,
                duration_millis,
                output,
                truncated,
                styled,
            } => transcript.push(ReplayedItem::UserShellCommand {
                call_id,
                display: AgentToolCallDisplay {
                    subject: Some(command.clone()),
                    display: Some(
                        AgentToolDisplay::Command {
                            command,
                            cwd,
                            output,
                            exit_code,
                            duration_millis: Some(duration_millis),
                            truncated,
                            styled: None,
                        }
                        .with_metadata(&AgentToolDisplayMetadata {
                            styled_output: styled,
                            ..Default::default()
                        }),
                    ),
                },
            }),
            ConversationItem::WakeEvents { events } if !events.is_empty() => {
                transcript.push(ReplayedItem::BackgroundUpdates(
                    events.iter().map(|event| event.source.summary()).collect(),
                ))
            }
            _ => {}
        }
    }
    transcript
}

impl AgentBridge {
    /// Read the original command for an abbreviated start, or the finished display.
    /// Project the matching history items just as replay does, including on a peer.
    pub(super) fn read_tool_display(
        &self,
        session_id: AgentSessionId,
        turn_id: Option<AgentTurnId>,
        call_id: String,
        command_only: bool,
    ) {
        let agent = self.agent.clone();
        let backend = self.backend.clone();
        let mut request = AgentTranscriptPageRequest {
            session_id,
            page_size: self.page_size,
            cursor: None,
            through_revision: None,
            direction: AgentHistorySortDirection::Descending,
        };
        let mut reply = DisplayReply {
            app_event_tx: self.app_event_tx.clone(),
            session_id,
            call_id,
            display: None,
            command_only,
        };
        self.agent.runtime().handle().spawn_blocking(move || {
            let mut items = Vec::new();
            loop {
                let page = if backend.is_remote() {
                    let backend = backend.clone();
                    let request = request.clone();
                    super::workspace::block_on_backend(&agent, move || async move {
                        backend.transcript_page(request).await
                    })
                } else {
                    agent
                        .read_transcript_page(request.clone())
                        .map_err(|err| err.to_string())
                };
                let Ok(page) = page else { return };
                for item in page.items {
                    if turn_id.is_some() && item.turn_id != turn_id {
                        continue;
                    }
                    match &item.content {
                        ConversationItem::ToolOutput { call_id, .. }
                            if *call_id == reply.call_id =>
                        {
                            items.push((item.item_id.value(), item.content));
                        }
                        ConversationItem::ToolCall { call_id, .. }
                        | ConversationItem::UserShellCommand { call_id, .. }
                            if *call_id == reply.call_id =>
                        {
                            items.push((item.item_id.value(), item.content));
                            reply.shows(match transcript(&agent, items).pop() {
                                Some(ReplayedItem::Tool {
                                    subject, display, ..
                                }) => Some(AgentToolCallDisplay { subject, display }),
                                Some(ReplayedItem::UserShellCommand { display, .. }) => {
                                    Some(display)
                                }
                                _ => None,
                            });
                            return;
                        }
                        _ => {}
                    }
                }
                let Some(cursor) = page.older_cursor else {
                    return;
                };
                request.cursor = Some(cursor);
                request.through_revision = Some(page.through_revision);
            }
        });
    }
}

fn command_script<'a>(name: &str, arguments: &'a serde_json::Value) -> Option<&'a str> {
    if name == "exec_command" {
        arguments.get("cmd")?.as_str()
    } else {
        None
    }
}

/// Sent when dropped: after the read, or in place of one.
struct DisplayReply {
    app_event_tx: AppEventSender,
    session_id: AgentSessionId,
    call_id: String,
    display: Option<AgentToolCallDisplay>,
    command_only: bool,
}

impl DisplayReply {
    fn shows(&mut self, display: Option<AgentToolCallDisplay>) {
        self.display = display;
    }
}

impl Drop for DisplayReply {
    fn drop(&mut self) {
        if self.command_only {
            if let Some(script) = self.display.take().and_then(|shown| shown.subject) {
                self.app_event_tx
                    .send(AppEvent::AgentReply(AgentReply::Update(Box::new(
                        TurnUpdate::CommandScript(
                            self.session_id,
                            std::mem::take(&mut self.call_id),
                            script,
                        ),
                    ))));
            }
            return;
        }
        self.app_event_tx
            .send(AppEvent::AgentReply(AgentReply::ToolDisplayed {
                session_id: self.session_id,
                call_id: std::mem::take(&mut self.call_id),
                display: self.display.take(),
            }));
    }
}

#[cfg(test)]
mod tests;
