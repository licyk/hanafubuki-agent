#[cfg(test)]
use super::Local;
use super::{AgentBackend, BackendFuture, Remote};
use hanafubuki_agent_app_server_protocol::{method, payload::ToolDisplayParams};
use hanafubuki_agent_client_types::AgentPresentedPage;
use hanafubuki_agent_session_types::{
    AgentSessionId, AgentToolCallDisplay, AgentTranscriptPageRequest, AgentTurnId,
};
pub trait PresentationBackend {
    fn file_references(
        &self,
        request: AgentTranscriptPageRequest,
    ) -> BackendFuture<'_, hanafubuki_agent_client_types::AgentFileReferencePage>;
    fn presented_page(
        &self,
        request: AgentTranscriptPageRequest,
        side: bool,
    ) -> BackendFuture<'_, AgentPresentedPage>;
    fn tool_display(
        &self,
        id: AgentSessionId,
        turn: Option<AgentTurnId>,
        call: String,
    ) -> BackendFuture<'_, Option<AgentToolCallDisplay>>;
}
#[cfg(test)]
impl PresentationBackend for Local {
    fn file_references(
        &self,
        request: AgentTranscriptPageRequest,
    ) -> BackendFuture<'_, hanafubuki_agent_client_types::AgentFileReferencePage> {
        Box::pin(async move { self.agent.file_references(request) })
    }
    fn presented_page(
        &self,
        request: AgentTranscriptPageRequest,
        side: bool,
    ) -> BackendFuture<'_, AgentPresentedPage> {
        Box::pin(async move {
            let id = request.session_id;
            let older = request.cursor.is_some();
            let page = self
                .agent
                .read_transcript_page(request)
                .map_err(|e| e.to_string())?;
            self.agent
                .present_transcript_page(id, page, side, older)
                .map_err(|e| e.to_string())
        })
    }
    fn tool_display(
        &self,
        id: AgentSessionId,
        turn: Option<AgentTurnId>,
        call: String,
    ) -> BackendFuture<'_, Option<AgentToolCallDisplay>> {
        Box::pin(async move {
            self.agent
                .tool_display_at(id, turn, &call, None)
                .map(|found| found.map(|(_, display)| display))
                .map_err(|e| e.to_string())
        })
    }
}
impl PresentationBackend for Remote {
    fn file_references(
        &self,
        mut request: AgentTranscriptPageRequest,
    ) -> BackendFuture<'_, hanafubuki_agent_client_types::AgentFileReferencePage> {
        Box::pin(async move {
            request.session_id = AgentSessionId::new(self.peer_of(request.session_id)?);
            self.service
                .request(method::METHOD_HISTORY_FILE_REFERENCES, &request)
                .await
        })
    }
    fn presented_page(
        &self,
        mut request: AgentTranscriptPageRequest,
        side: bool,
    ) -> BackendFuture<'_, AgentPresentedPage> {
        Box::pin(async move {
            request.session_id = AgentSessionId::new(self.peer_of(request.session_id)?);
            let wire: serde_json::Value = self
                .service
                .request(method::METHOD_HISTORY_PRESENTED_PAGE, &request)
                .await?;
            let classic = self
                .service
                .server()
                .is_some_and(|server| !server.rich_history);
            let needs_work_turns = wire["items"].as_array().is_some_and(|items| {
                items.iter().any(|item| match item["type"].as_str() {
                    Some("plan" | "backgroundUpdates") => item.get("turn").is_none(),
                    Some("compacted" | "permissionReview" | "userShellCommand") => {
                        item["value"].get("turn").is_none()
                    }
                    _ => false,
                })
            });
            let mut page: AgentPresentedPage = serde_json::from_value(wire).map_err(|_| {
                "invalid history/presented-page result: expected items, olderCursor and throughRevision".to_owned()
            })?;
            if classic || needs_work_turns {
                request.through_revision = Some(page.through_revision);
                if let Ok(raw) = self
                    .service
                    .request(method::METHOD_HISTORY_TRANSCRIPT, &request)
                    .await
                {
                    attach_missing_metadata(
                        &mut page,
                        raw,
                        side.then_some(request.session_id),
                        classic,
                    );
                }
            }
            for entry in &mut page.items {
                use hanafubuki_agent_client_types::AgentTranscriptEntry;
                let source = match entry {
                    AgentTranscriptEntry::Tool {
                        turn: Some((source, _)),
                        ..
                    }
                    | AgentTranscriptEntry::Reasoning {
                        turn: Some((source, _)),
                        ..
                    }
                    | AgentTranscriptEntry::Assistant {
                        turn: Some((source, _)),
                        ..
                    }
                    | AgentTranscriptEntry::UserShellCommand {
                        turn: Some((source, _)),
                        ..
                    }
                    | AgentTranscriptEntry::Compacted {
                        turn: Some((source, _)),
                        ..
                    }
                    | AgentTranscriptEntry::Plan {
                        turn: Some((source, _)),
                        ..
                    }
                    | AgentTranscriptEntry::BackgroundUpdates {
                        turn: Some((source, _)),
                        ..
                    }
                    | AgentTranscriptEntry::PermissionReview(
                        hanafubuki_agent_client_types::AgentTranscriptReview {
                            turn: Some((source, _)),
                            ..
                        },
                    )
                    | AgentTranscriptEntry::TurnTiming { source, .. }
                    | AgentTranscriptEntry::FinalAnswer { source, .. } => source,
                    _ => continue,
                };
                *source = self.display_session_id(*source).value();
            }
            Ok(page)
        })
    }
    fn tool_display(
        &self,
        id: AgentSessionId,
        turn: Option<AgentTurnId>,
        call: String,
    ) -> BackendFuture<'_, Option<AgentToolCallDisplay>> {
        Box::pin(async move {
            self.service
                .request(
                    method::METHOD_HISTORY_TOOL_DISPLAY,
                    &ToolDisplayParams {
                        session_id: self.peer_of(id)?,
                        turn_id: turn.map(|t| t.value()),
                        call_id: call,
                    },
                )
                .await
        })
    }
}

// Older peers present the work without ownership. The canonical page at the
// same revision supplies it; classic peers also omit assistant IDs and timing.
fn attach_missing_metadata(
    page: &mut AgentPresentedPage,
    raw: hanafubuki_agent_session_types::AgentTranscriptPage,
    side: Option<AgentSessionId>,
    classic: bool,
) {
    use hanafubuki_agent_client_types::AgentTranscriptEntry as Entry;
    use hanafubuki_agent_session_types::ConversationItem;
    let records = raw
        .items
        .split(|item| side.is_some_and(|id| id != item.source_session_id))
        .next()
        .unwrap_or_default();
    let mut messages = records.iter().rev().filter_map(|item| {
        if let ConversationItem::AssistantMessage {
            message_id,
            phase,
            text,
            ..
        } = &item.content
        {
            if !text.trim().is_empty() {
                return Some((item, *message_id, *phase, text));
            }
        }
        None
    });
    let mut reasoning = records
        .iter()
        .rev()
        .filter(|item| matches!(item.content, ConversationItem::Reasoning { .. }));
    let turn_key = |item: &hanafubuki_agent_session_types::AgentHistoryItem| {
        item.turn_id
            .map(|turn| (item.source_session_id.value(), turn.value()))
    };
    // These entries were already present before the server attributed turn work.
    let mut plans = records.iter().rev().filter_map(|item| match &item.content {
        ConversationItem::AssistantMessage {
            message_id,
            proposed_plan: Some(plan),
            ..
        } => Some((item, *message_id, &plan.text)),
        _ => None,
    });
    let mut wakes = records.iter().rev().filter(|item| {
        matches!(&item.content,
        ConversationItem::WakeEvents { events } if !events.is_empty())
    });
    let mut compactions = records
        .iter()
        .rev()
        .filter(|item| matches!(item.content, ConversationItem::CompactionSummary { .. }));
    for entry in &mut page.items {
        match entry {
            Entry::UserShellCommand { call_id, turn, .. } => {
                *turn = records.iter().find(|item| matches!(&item.content,
                    ConversationItem::UserShellCommand { call_id: saved, .. } if saved == call_id
                )).and_then(turn_key);
            }
            Entry::Compacted { item_id, turn, .. } => {
                if let Some(record) = compactions
                    .next()
                    .filter(|item| item.item_id.value() == *item_id)
                {
                    // Old servers could assign a manual /compact to the previous answer.
                    *turn = turn_key(record).filter(|key| {
                        !records.iter().any(|before| {
                            turn_key(before) == Some(*key)
                                && before.logical_order < record.logical_order
                                && before.turn_final_answer_message_id.is_some()
                        })
                    });
                }
            }
            Entry::PermissionReview(review) => {
                review.turn = records.iter().find(|item| matches!(&item.content,
                    ConversationItem::PermissionReview { review_id, .. } if review_id == &review.review_id
                )).and_then(turn_key);
            }
            Entry::Plan {
                text,
                turn,
                message_id,
            } => {
                if let Some((item, id, _)) = plans.next().filter(|(_, _, plan)| *plan == text) {
                    *turn = turn_key(item);
                    *message_id = Some(id);
                }
            }
            Entry::BackgroundUpdates { turn, .. } => *turn = wakes.next().and_then(turn_key),
            Entry::Assistant {
                text,
                turn,
                message_id,
                phase,
            } if classic => {
                if let Some((record, id, saved_phase, _)) =
                    messages.next().filter(|(_, _, _, saved)| *saved == text)
                {
                    *turn = turn_key(record);
                    *message_id = Some(id);
                    *phase = saved_phase;
                }
            }
            Entry::Reasoning { item_id, turn, .. } if classic => {
                if let Some(record) = reasoning
                    .next()
                    .filter(|record| record.item_id.value() == *item_id)
                {
                    *turn = turn_key(record);
                }
            }
            _ => {}
        }
    }
    if !classic {
        return;
    }
    for record in records {
        let Some((source, turn)) = turn_key(record) else {
            continue;
        };
        if record.timing != Default::default() {
            page.items.push(Entry::TurnTiming {
                source,
                turn,
                timing: record.timing,
            });
        }
        if let Some(message_id) = record.turn_final_answer_message_id {
            page.items.push(Entry::FinalAnswer {
                source,
                turn,
                message_id: Some(message_id),
            });
        }
    }
}

#[cfg(test)]
mod tests;
