use super::*;
use crate::trajectory::records::{Header, Previous};
mod records;
use records::{Frame, Replaced};
use sha2::{Digest, Sha256};
use std::collections::HashMap;

#[derive(Default)]
pub struct EphemeralAgentHistoryStore {
    next_session_id: parking_lot::Mutex<u64>,
    frames: parking_lot::Mutex<HashMap<AgentSessionId, Vec<Frame>>>,
    sessions: parking_lot::Mutex<std::collections::HashMap<AgentSessionId, AgentRecoveredSession>>,
    fork_checkpoints: parking_lot::Mutex<
        std::collections::HashMap<
            AgentSessionId,
            (AgentHistoryBase, AgentModelContextBoundary, AgentRevision),
        >,
    >,
    attachments: parking_lot::Mutex<
        std::collections::HashMap<(AgentSessionId, crate::AgentAttachmentId), Vec<u8>>,
    >,
    turn_usage: parking_lot::Mutex<
        std::collections::HashMap<(AgentSessionId, AgentTurnId), crate::AgentModelUsage>,
    >,
    /// Each session's compression chain, folded as its links arrive; a load
    /// puts its state in the runtime.
    compression:
        parking_lot::Mutex<std::collections::HashMap<AgentSessionId, crate::AgentCompressionChain>>,
    /// Each session's content store, as last written.
    content_stores:
        parking_lot::Mutex<std::collections::HashMap<AgentSessionId, crate::AgentContentStore>>,
}

impl EphemeralAgentHistoryStore {
    fn add_link(&self, runtime: &mut PersistedAgentRuntimeState) {
        if let Some(link) = runtime.compression_update.take() {
            self.compression
                .lock()
                .entry(runtime.id)
                .or_default()
                .push(link);
        }
    }

    fn loaded(&self, session: &AgentRecoveredSession) -> AgentRecoveredSession {
        let mut session = session.clone();
        session.runtime.compression = self
            .compression
            .lock()
            .get(&session.runtime.id)
            .and_then(|chain| chain.state().cloned());
        session
    }
}

impl AgentHistoryStore for EphemeralAgentHistoryStore {
    fn allocate_session_id(&self) -> Result<AgentSessionId, AgentHistoryStoreError> {
        let mut next = self.next_session_id.lock();
        if *next == 0 {
            *next = 1;
        }
        let id = AgentSessionId::new(*next);
        *next = next.checked_add(1).expect("Agent session id exhausted");
        Ok(id)
    }

    fn create_session(
        &self,
        mut commit: AgentConversationCommit,
    ) -> Result<(), AgentHistoryStoreError> {
        self.compression.lock().remove(&commit.runtime.id);
        self.add_link(&mut commit.runtime);
        let mut frame = Frame::commit(&commit, 0, Previous::default());
        let mut sessions = self.sessions.lock();
        let model_context = appended_items(commit.history_mutations);
        frame.items.end = model_context.len();
        self.frames.lock().insert(commit.runtime.id, vec![frame]);
        sessions.insert(
            commit.runtime.id,
            AgentRecoveredSession {
                runtime: commit.runtime,
                model_context,
            },
        );
        Ok(())
    }

    fn append_commit(
        &self,
        mut commit: AgentConversationCommit,
    ) -> Result<(), AgentHistoryStoreError> {
        let mut sessions = self.sessions.lock();
        if !sessions.contains_key(&commit.runtime.id) {
            return Err(AgentHistoryStoreError::NotFound {
                session_id: commit.runtime.id,
            });
        }
        if let Some(usage) = commit.runtime.usage {
            for mutation in &commit.history_mutations {
                if let AgentHistoryMutation::AppendItem { item } = mutation {
                    if let ConversationItem::TurnStart { turn_id } = item.content {
                        self.turn_usage
                            .lock()
                            .insert((commit.runtime.id, turn_id), usage);
                    }
                }
            }
        }
        self.add_link(&mut commit.runtime);
        let session =
            sessions
                .get_mut(&commit.runtime.id)
                .ok_or(AgentHistoryStoreError::NotFound {
                    session_id: commit.runtime.id,
                })?;
        let mut frame = Frame::commit(
            &commit,
            session.model_context.len(),
            Previous::from_checkpoint(&session.runtime),
        );
        frame.replaced =
            apply_memory_mutations(&mut session.model_context, &commit.history_mutations);
        frame.items.end = session.model_context.len();
        self.frames
            .lock()
            .entry(commit.runtime.id)
            .or_default()
            .push(frame);
        session.runtime = commit.runtime;
        Ok(())
    }

    fn append_delta(&self, delta: AgentConversationDelta) -> Result<(), AgentHistoryStoreError> {
        let mut sessions = self.sessions.lock();
        let session =
            sessions
                .get_mut(&delta.session_id)
                .ok_or(AgentHistoryStoreError::NotFound {
                    session_id: delta.session_id,
                })?;
        let start = session.model_context.len();
        let replaced = apply_memory_mutations(&mut session.model_context, &delta.history_mutations);
        self.frames
            .lock()
            .entry(delta.session_id)
            .or_default()
            .push(Frame {
                revision: delta.session_revision,
                measurements: delta.measurements,
                header: Header::default(),
                replaced,
                items: start..session.model_context.len(),
            });
        Ok(())
    }

    /// In memory, the append completes, and is acknowledged, at once, and
    /// so do its follow-ups.
    fn enqueue_commit(&self, commit: AgentConversationCommit, ack: AgentHistoryAppendAck) {
        ack.acknowledge(self.append_commit(commit), |commit| {
            self.append_commit(commit)
        });
    }

    fn enqueue_delta(&self, delta: AgentConversationDelta, ack: AgentHistoryAppendAck) {
        ack.acknowledge(self.append_delta(delta), |commit| {
            self.append_commit(commit)
        });
    }

    fn usage_before_turn(
        &self,
        session_id: AgentSessionId,
        turn_id: AgentTurnId,
    ) -> Result<Option<crate::AgentModelUsage>, AgentHistoryStoreError> {
        Ok(self.turn_usage.lock().get(&(session_id, turn_id)).copied())
    }

    fn fork_checkpoint_revision(
        &self,
        session_id: AgentSessionId,
        base: AgentHistoryBase,
        boundary: &AgentModelContextBoundary,
    ) -> Result<Option<AgentRevision>, AgentHistoryStoreError> {
        Ok(self
            .fork_checkpoints
            .lock()
            .get(&session_id)
            .filter(|(at, inherited, _)| *at == base && inherited == boundary)
            .map(|(_, _, revision)| *revision))
    }

    fn create_fork(
        &self,
        source_session_id: AgentSessionId,
        _point: AgentHistoryForkPoint,
        mut commit: AgentConversationCommit,
    ) -> Result<AgentHistoryBase, AgentHistoryStoreError> {
        let base = AgentHistoryBase {
            session_id: source_session_id,
            end_ordinal_exclusive: 0,
            end_byte_offset: 0,
        };
        commit.runtime.history_base = Some(base);
        self.create_session(commit)?;
        Ok(base)
    }

    fn create_fork_at_head(
        &self,
        source_session_id: AgentSessionId,
        _source_revision: AgentRevision,
        mut commit: AgentConversationCommit,
    ) -> Result<AgentHistoryBase, AgentHistoryStoreError> {
        if !self.sessions.lock().contains_key(&source_session_id) {
            return Err(AgentHistoryStoreError::NotFound {
                session_id: source_session_id,
            });
        }
        let base = AgentHistoryBase {
            session_id: source_session_id,
            end_ordinal_exclusive: 0,
            end_byte_offset: 0,
        };
        if let AgentModelContextBoundary::Compacted { .. } = &commit.runtime.model_context_boundary
        {
            let sessions = self.sessions.lock();
            if let Some(parent) = sessions.get(&source_session_id) {
                let boundary = &parent.runtime.model_context_boundary;
                if boundary == &commit.runtime.model_context_boundary {
                    let mut proofs = self.fork_checkpoints.lock();
                    let revision = proofs
                        .get(&source_session_id)
                        .filter(|(_, inherited, _)| inherited == boundary)
                        .map_or(parent.runtime.revision, |(_, _, revision)| *revision);
                    proofs.insert(commit.runtime.id, (base, boundary.clone(), revision));
                }
            }
        }
        commit.runtime.history_base = Some(base);
        self.create_session(commit)?;
        Ok(base)
    }

    fn stage_image_attachment(
        &self,
        session_id: AgentSessionId,
        image: crate::PreparedAgentImage,
    ) -> Result<crate::AgentImageAttachmentRef, AgentHistoryStoreError> {
        if !self.sessions.lock().contains_key(&session_id) {
            return Err(AgentHistoryStoreError::NotFound { session_id });
        }
        let digest = Sha256::digest(&image.bytes)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        let attachment_id = crate::AgentAttachmentId::from_sha256(digest);
        let byte_length = u64::try_from(image.bytes.len()).map_err(|_| {
            AgentHistoryStoreError::Io("attachment byte length exceeds u64".to_string())
        })?;
        self.attachments
            .lock()
            .insert((session_id, attachment_id.clone()), image.bytes);
        Ok(crate::AgentImageAttachmentRef {
            attachment_id,
            source_session_id: session_id,
            mime_type: image.mime_type,
            byte_length,
            width: image.width,
            height: image.height,
            display_name: image.display_name,
            detail: image.detail,
            tool_output_index: None,
        })
    }

    fn load_image_attachment(
        &self,
        attachment: &crate::AgentImageAttachmentRef,
    ) -> Result<Vec<u8>, AgentHistoryStoreError> {
        self.attachments
            .lock()
            .get(&(
                attachment.source_session_id,
                attachment.attachment_id.clone(),
            ))
            .cloned()
            .ok_or_else(|| {
                AgentHistoryStoreError::CorruptHistory(format!(
                    "image attachment {} is missing",
                    attachment.attachment_id.as_str()
                ))
            })
    }

    fn cleanup_unreferenced_image_attachments(
        &self,
        session_id: AgentSessionId,
    ) -> Result<(), AgentHistoryStoreError> {
        let referenced = self
            .sessions
            .lock()
            .values()
            .flat_map(|session| session.model_context.iter())
            .flat_map(|item| match &item.content {
                ConversationItem::UserMessage { images, .. }
                | ConversationItem::SteeringMessage { images, .. }
                | ConversationItem::ToolOutput { images, .. } => images.clone(),
                _ => Vec::new(),
            })
            .filter(|image| image.source_session_id == session_id)
            .map(|image| image.attachment_id)
            .collect::<std::collections::HashSet<_>>();
        self.attachments
            .lock()
            .retain(|(owner, id), _| *owner != session_id || referenced.contains(id));
        Ok(())
    }

    fn load_visible_image_attachment(
        &self,
        session_id: AgentSessionId,
        attachment: &crate::AgentImageAttachmentRef,
    ) -> Result<Vec<u8>, AgentHistoryStoreError> {
        let sessions = self.sessions.lock();
        let mut current = Some(session_id);
        let mut visible = false;
        while let Some(id) = current {
            if let Some(session) = sessions.get(&id) {
                visible |= session
                    .model_context
                    .iter()
                    .any(|item| match &item.content {
                        ConversationItem::UserMessage { images, .. }
                        | ConversationItem::SteeringMessage { images, .. }
                        | ConversationItem::ToolOutput { images, .. } => {
                            images.contains(attachment)
                        }
                        _ => false,
                    });
                if visible {
                    break;
                }
            }
            current = sessions
                .get(&id)
                .and_then(|session| session.runtime.history_base.map(|base| base.session_id));
        }
        drop(sessions);
        if !visible {
            return Err(AgentHistoryStoreError::NotFound { session_id });
        }
        self.load_image_attachment(attachment)
    }

    fn flush_session(&self, _session_id: AgentSessionId) -> Result<(), AgentHistoryStoreError> {
        Ok(())
    }

    fn shutdown_session(&self, _session_id: AgentSessionId) -> Result<(), AgentHistoryStoreError> {
        Ok(())
    }

    fn discard_live_session(&self, _session_id: AgentSessionId) {}

    fn release_session_claim(&self, _session_id: AgentSessionId) {}

    fn write_compression_store(
        &self,
        session_id: AgentSessionId,
        store: &crate::AgentContentStore,
    ) -> Result<(), AgentHistoryStoreError> {
        if !self.sessions.lock().contains_key(&session_id) {
            return Err(AgentHistoryStoreError::NotFound { session_id });
        }
        self.content_stores.lock().insert(session_id, store.clone());
        Ok(())
    }

    fn load_compression_store(
        &self,
        session_id: AgentSessionId,
    ) -> Result<Option<crate::AgentContentStore>, AgentHistoryStoreError> {
        Ok(self.content_stores.lock().get(&session_id).cloned())
    }

    fn load_recovery_candidates(
        &self,
    ) -> Result<Vec<Result<AgentRecoveredSession, AgentRecoveryLoadFailure>>, AgentHistoryStoreError>
    {
        Ok(self
            .sessions
            .lock()
            .values()
            .map(|session| Ok(self.loaded(session)))
            .collect())
    }

    fn load_runtime_state(
        &self,
        session_id: AgentSessionId,
    ) -> Result<PersistedAgentRuntimeState, AgentHistoryStoreError> {
        self.sessions
            .lock()
            .get(&session_id)
            .map(|session| self.loaded(session).runtime)
            .ok_or(AgentHistoryStoreError::NotFound { session_id })
    }

    fn load_latest_model_context(
        &self,
        session_id: AgentSessionId,
    ) -> Result<Vec<AgentHistoryItem>, AgentHistoryStoreError> {
        self.sessions
            .lock()
            .get(&session_id)
            .map(|session| session.model_context.clone())
            .ok_or(AgentHistoryStoreError::NotFound { session_id })
    }

    fn list_sessions_page(
        &self,
        _request: AgentSessionListRequest,
    ) -> Result<AgentSessionPage, AgentHistoryStoreError> {
        Ok(AgentSessionPage {
            sessions: Vec::new(),
            next_cursor: None,
        })
    }

    fn list_record_page(
        &self,
        request: &crate::trajectory::TrajectoryPageRequest,
        local_only: bool,
    ) -> Result<Option<crate::trajectory::records::RecordPage>, AgentHistoryStoreError> {
        let _ = local_only;
        self.record_page(request).map(Some)
    }

    fn list_items_page(
        &self,
        request: AgentTranscriptPageRequest,
    ) -> Result<AgentTranscriptPage, AgentHistoryStoreError> {
        let sessions = self.sessions.lock();
        let session =
            sessions
                .get(&request.session_id)
                .ok_or(AgentHistoryStoreError::NotFound {
                    session_id: request.session_id,
                })?;
        memory_page(
            &session.model_context,
            session.runtime.revision,
            request.page_size,
            request.cursor.as_deref(),
            request.direction,
        )
    }

    fn list_turn_items_page(
        &self,
        request: AgentTurnPageRequest,
    ) -> Result<AgentTranscriptPage, AgentHistoryStoreError> {
        let sessions = self.sessions.lock();
        let session =
            sessions
                .get(&request.session_id)
                .ok_or(AgentHistoryStoreError::NotFound {
                    session_id: request.session_id,
                })?;
        let items = session
            .model_context
            .iter()
            .filter(|item| item.turn_id == Some(request.turn_id))
            .cloned()
            .collect::<Vec<_>>();
        memory_page(
            &items,
            session.runtime.revision,
            request.page_size,
            request.cursor.as_deref(),
            request.direction,
        )
    }

    fn archive_session(
        &self,
        _session_id: AgentSessionId,
        _expected_revision: AgentRevision,
    ) -> Result<(), AgentHistoryStoreError> {
        Ok(())
    }

    fn restore_session(
        &self,
        _session_id: AgentSessionId,
        _expected_revision: AgentRevision,
    ) -> Result<(), AgentHistoryStoreError> {
        Ok(())
    }

    fn check_sessions_deletable(
        &self,
        _session_ids: &[AgentSessionId],
    ) -> Result<(), AgentHistoryStoreError> {
        Ok(())
    }

    fn delete_sessions_confirmed(
        &self,
        session_ids: &[AgentSessionId],
    ) -> Result<(), AgentHistoryStoreError> {
        let mut sessions = self.sessions.lock();
        self.turn_usage
            .lock()
            .retain(|(session_id, _), _| !session_ids.contains(session_id));
        self.fork_checkpoints
            .lock()
            .retain(|id, _| !session_ids.contains(id));
        for session_id in session_ids {
            sessions.remove(session_id);
            self.frames.lock().remove(session_id);
        }
        self.attachments
            .lock()
            .retain(|(session_id, _), _| !session_ids.contains(session_id));
        self.content_stores
            .lock()
            .retain(|session_id, _| !session_ids.contains(session_id));
        Ok(())
    }

    fn repair_session_projection(
        &self,
        _session_id: AgentSessionId,
    ) -> Result<(), AgentHistoryStoreError> {
        Ok(())
    }

    fn shutdown(&self, _deadline: std::time::Instant) -> Vec<AgentHistoryStoreError> {
        Vec::new()
    }
}

/// One page of `items`, which are oldest first: newest first when
/// descending. A cursor is the index the next page stops before (descending)
/// or starts at (ascending).
fn memory_page(
    items: &[AgentHistoryItem],
    revision: AgentRevision,
    page_size: usize,
    cursor: Option<&str>,
    direction: AgentHistorySortDirection,
) -> Result<AgentTranscriptPage, AgentHistoryStoreError> {
    let cursor = cursor
        .map(|cursor| {
            cursor
                .parse::<usize>()
                .ok()
                .filter(|index| *index <= items.len())
                .ok_or_else(|| AgentHistoryStoreError::InvalidCursor(cursor.to_string()))
        })
        .transpose()?;
    let (items, older_cursor, newer_cursor) = match direction {
        AgentHistorySortDirection::Descending => {
            let end = cursor.unwrap_or(items.len());
            let start = end.saturating_sub(page_size);
            let page = items[start..end].iter().rev().cloned().collect();
            (page, (start > 0).then(|| start.to_string()), None)
        }
        AgentHistorySortDirection::Ascending => {
            let start = cursor.unwrap_or(0);
            let end = start.saturating_add(page_size).min(items.len());
            let page = items[start..end].to_vec();
            (page, None, (end < items.len()).then(|| end.to_string()))
        }
    };
    Ok(AgentTranscriptPage {
        items,
        older_cursor,
        newer_cursor,
        through_revision: revision,
    })
}

fn appended_items(mutations: Vec<AgentHistoryMutation>) -> Vec<AgentHistoryItem> {
    let mut items = Vec::new();
    apply_memory_mutations(&mut items, &mutations);
    items
}

fn apply_memory_mutations(
    items: &mut Vec<AgentHistoryItem>,
    mutations: &[AgentHistoryMutation],
) -> Vec<Replaced> {
    let mut replaced = Vec::new();
    for mutation in mutations {
        match mutation {
            AgentHistoryMutation::AppendItem { item } => items.push(item.clone()),
            AgentHistoryMutation::UpsertItemSnapshot { item } => {
                if let Some((index, existing)) = items
                    .iter_mut()
                    .enumerate()
                    .find(|(_, existing)| existing.item_id == item.item_id)
                {
                    if existing.item_revision < item.item_revision {
                        let prior = std::mem::replace(existing, item.clone());
                        replaced.push(Replaced::new(index, prior, item));
                    }
                } else {
                    items.push(item.clone());
                }
            }
            AgentHistoryMutation::SetModelContextBoundary { .. } => {}
        }
    }
    replaced
}
