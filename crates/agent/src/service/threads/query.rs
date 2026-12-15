use super::*;
use hanafubuki_agent_app_server_protocol::threads::{
    MessageOrigin, ThreadList, ThreadListQuery, ThreadMessage, ThreadPage, ThreadReadQuery,
};
use hanafubuki_agent_kernel::{
    AgentRevision, AgentSessionListRequest, AgentTranscriptPageRequest, AgentWakeSource,
};
use hanafubuki_agent_memory::redact_memory_text;

impl ThreadSessions {
    pub(crate) async fn list(
        &self,
        access: ThreadAccess,
        query: ThreadListQuery,
        cancel: CancellationToken,
    ) -> Result<ThreadList> {
        let service = self.clone();
        self.blocking
            .run("list shared threads", move || {
                service.list_page(&access, query, cancel)
            })
            .await?
    }

    fn list_page(
        &self,
        access: &ThreadAccess,
        query: ThreadListQuery,
        cancel: CancellationToken,
    ) -> Result<ThreadList> {
        let mut request = AgentSessionListRequest {
            lifecycle: if query.archived {
                AgentSessionLifecycle::Archived
            } else {
                AgentSessionLifecycle::Available
            },
            cursor: query.cursor,
            search: query.search,
            cwd: query.cwd,
            ..Default::default()
        };
        let mut threads = vec![];
        let mut boundary = None;
        // A short page or a cursor must not reveal hidden rows. Only expose
        // the cursor just after the last visible row, and only if a further
        // visible row exists.
        loop {
            if cancel.is_cancelled() {
                return Err(AgentToolError::Cancelled);
            }
            let full = threads.len() >= query.page_size;
            if !full {
                request.page_size = query.page_size - threads.len();
            } else {
                request.page_size = hanafubuki_agent_kernel::AGENT_SESSION_PAGE_SIZE_MAX;
            }
            let page = self
                .core
                .list_sessions_page(request.clone())
                .map_err(failed)?;
            for summary in page.sessions {
                let id = summary.session_id;
                if summary.origin.is_some() || access.is_self(id) || !access.visible(id) {
                    continue;
                }
                if full {
                    return Ok(ThreadList {
                        threads,
                        next_cursor: boundary,
                    });
                }
                let view = match self.observe(access, id, None) {
                    Ok(observed) => self.view(&observed, None)?,
                    Err(_) => continue,
                };
                threads.push(view);
            }
            if page.next_cursor.is_none() {
                return Ok(ThreadList {
                    threads,
                    next_cursor: None,
                });
            }
            if !full && threads.len() == query.page_size {
                boundary = page.next_cursor.clone();
            }
            request.cursor = page.next_cursor;
        }
    }

    pub(crate) async fn read(
        &self,
        access: ThreadAccess,
        query: ThreadReadQuery,
        cancel: CancellationToken,
    ) -> Result<ThreadPage> {
        let service = self.clone();
        self.blocking
            .run("read shared thread", move || {
                if cancel.is_cancelled() {
                    return Err(AgentToolError::Cancelled);
                }
                let id = AgentSessionId::new(query.thread_id);
                let observed = service.observe(&access, id, None)?;
                let thread = service.view(&observed, None)?;
                let page = service
                    .reader
                    .read_transcript_page(AgentTranscriptPageRequest {
                        session_id: id,
                        page_size: query.page_size,
                        cursor: query.cursor,
                        direction: AgentHistorySortDirection::Descending,
                        through_revision: query.through_revision.map(AgentRevision::new),
                    })
                    .map_err(failed)?;
                let secrets = service.reader.thread_secrets().map_err(failed)?;
                let redact = |text: &str| redact_memory_text(text, &secrets);
                let mut messages = vec![];
                for item in page.items {
                    match item.content {
                        ConversationItem::UserMessage { text, .. }
                        | ConversationItem::SteeringMessage { text, .. } => {
                            messages.push(ThreadMessage::User {
                                text: redact(&text),
                            })
                        }
                        ConversationItem::AssistantMessage { text, .. } => {
                            messages.push(ThreadMessage::Assistant {
                                text: redact(&text),
                            })
                        }
                        ConversationItem::WakeEvents { events } => {
                            for event in events {
                                if let AgentWakeSource::ThreadMessage { origin, text } =
                                    event.source
                                {
                                    messages.push(ThreadMessage::Thread {
                                        origin: MessageOrigin {
                                            node_id: origin.node_id,
                                            thread_id: origin.thread_id.value(),
                                            operation_id: origin.operation_id,
                                            queued_at: event.queued_at,
                                        },
                                        text: redact(&text),
                                    });
                                }
                            }
                        }
                        _ => {}
                    }
                }
                Ok(ThreadPage {
                    thread,
                    messages,
                    older_cursor: page.older_cursor,
                    through_revision: page.through_revision.value(),
                })
            })
            .await?
    }
}
