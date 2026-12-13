//! Storage contract. These values are not wire or persistence formats.
use super::{RequestSample, TrajectoryPageRequest};
use crate::{
    AgentActivityKind, AgentActivityPhase, AgentActivitySnapshot, AgentHistoryItem,
    AgentHistoryItemId, AgentHistoryMutation, AgentHistorySortDirection, AgentHistoryStoreError,
    AgentModelUsage, AgentRevision, AgentSessionId, AgentTurnId, AgentTurnPhase, AgentTurnTiming,
    ConversationItem, PersistedAgentRuntimeState, AGENT_TRANSCRIPT_PAGE_SIZE_MAX,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::ops::Range;

pub struct RecordPage {
    pub revision: AgentRevision,
    pub end: u64,
    pub older: Option<String>,
    pub newer: Option<String>,
    pub records: Vec<Record>,
}

pub struct Record {
    pub source: AgentSessionId,
    pub ordinal: u64,
    pub header: Header,
    pub measurements: Vec<super::Measurement>,
    pub items: Vec<AgentHistoryItem>,
}

#[derive(Clone, Default)]
pub struct Header {
    pub turn_started: Option<(AgentTurnId, u64)>,
    pub compaction: Option<Box<super::CompactionInfo>>,
    pub step: Option<u32>,
    pub response: Option<RequestSample>,
    pub tool_spans: Vec<(AgentHistoryItemId, ActivitySpan)>,
    pub terminal_origins: Vec<(u64, String)>,
    pub ended: Option<(AgentTurnId, AgentTurnPhase, AgentTurnTiming)>,
}

#[derive(Clone, Copy)]
pub struct ActivitySpan {
    pub started_ms: u64,
    pub elapsed_ms: u64,
}

impl ActivitySpan {
    fn finished(activity: &AgentActivitySnapshot, turn_start: u128) -> Option<Self> {
        if activity.started_at < turn_start || !activity.phase.is_terminal() {
            return None;
        }
        let started_ms = u64::try_from(activity.started_at).ok()?;
        let end = u64::try_from(activity.finished_at?).ok()?;
        Some(Self {
            started_ms,
            elapsed_ms: end.checked_sub(started_ms)?,
        })
    }
}

/// A response checkpoint may have simply retained the last reported
/// prompt. Only an advance by this response's counters confirms attribution.
#[derive(Clone, Copy, Default)]
pub struct Previous {
    usage: Option<AgentModelUsage>,
    terminal: Option<AgentTurnId>,
    compaction: Option<(crate::AgentCompactionId, crate::AgentCompactionStatus)>,
}

impl Previous {
    pub fn from_checkpoint(state: &PersistedAgentRuntimeState) -> Self {
        Self {
            usage: state.usage,
            compaction: state.compaction.as_ref().map(|c| (c.id, c.status)),
            terminal: state
                .turn
                .as_ref()
                .filter(|t| t.phase.is_terminal())
                .map(|t| t.id),
        }
    }

    pub fn observe(
        &mut self,
        state: &PersistedAgentRuntimeState,
        changes: &[AgentHistoryMutation],
    ) -> Header {
        let previous = std::mem::replace(self, Self::from_checkpoint(state));
        let mut header = Header::default();
        if self.compaction != previous.compaction {
            header.compaction =
                super::CompactionInfo::transition(state, previous.compaction).map(Box::new);
        }
        let Some(turn) = state.turn.as_ref() else {
            return header;
        };
        header.turn_started = u64::try_from(turn.created_at).ok().map(|at| (turn.id, at));
        header.step = (turn.sampling_step > 0).then_some(turn.sampling_step);
        let mut response = false;
        for change in changes {
            let AgentHistoryMutation::AppendItem { item } = change else {
                continue;
            };
            if item.turn_id != Some(turn.id) {
                continue;
            }
            match &item.content {
                ConversationItem::AssistantMessage { .. }
                | ConversationItem::ToolCall { .. }
                | ConversationItem::Reasoning { .. } => response = true,
                ConversationItem::ToolOutput { call_id, .. } => {
                    let span = state
                        .activities
                        .iter()
                        .rev()
                        .find(|a| {
                            a.kind == AgentActivityKind::ToolInvocation
                                && a.call_id.as_ref() == Some(call_id)
                        })
                        .and_then(|a| ActivitySpan::finished(a, turn.created_at));
                    if let Some(span) = span {
                        header.tool_spans.push((item.item_id, span));
                    }
                }
                _ => {}
            }
        }
        if turn.phase.is_terminal() {
            if previous.terminal != Some(turn.id) {
                header.ended = Some((turn.id, turn.phase, turn.completion_timing()));
            }
            return header;
        }
        if response {
            header.terminal_origins = state
                .activities
                .iter()
                .rev()
                .filter_map(|activity| {
                    let execution = activity.execution.as_ref()?;
                    Some((
                        execution.execution_id,
                        execution.initiating_call_id.clone()?,
                    ))
                })
                .collect();
        }
        if turn.phase == AgentTurnPhase::Sampling && response {
            let mut sample = RequestSample::new(
                turn.id,
                turn.generation,
                turn.sampling_step,
                &state.config,
                state.context_window.window_id,
            );
            // HistoryCommitted settles sampling at the same instant as the turn
            // update. A retained activity from a previous step is not evidence.
            if let Some(span) = state
                .activities
                .iter()
                .rev()
                .find(|a| a.kind == AgentActivityKind::Sampling)
                .filter(|a| {
                    a.phase == AgentActivityPhase::Succeeded
                        && a.finished_at == Some(turn.updated_at)
                })
                .and_then(|a| ActivitySpan::finished(a, turn.created_at))
            {
                sample.started_ms = Some(span.started_ms);
                sample.elapsed_ms = Some(span.elapsed_ms);
            }
            if let Some(u) = state.usage {
                let input = u
                    .cumulative_input_tokens
                    .checked_sub(previous.usage.map_or(0, |p| p.cumulative_input_tokens));
                let output = u
                    .cumulative_output_tokens
                    .checked_sub(previous.usage.map_or(0, |p| p.cumulative_output_tokens));
                if (input != Some(0) || output != Some(0))
                    && input == Some(u.last_response_input_tokens)
                    && output == Some(u.last_response_output_tokens)
                {
                    sample.historical_usage(u);
                }
            }
            header.response = Some(sample);
        }
        header
    }
}

#[derive(Serialize, Deserialize)]
struct Cursor {
    session: AgentSessionId,
    revision: AgentRevision,
    end: u64,
    direction: AgentHistorySortDirection,
    source: AgentSessionId,
    ordinal: u64,
    search: Option<[u8; 32]>,
}

/// Intersect the page with already authorized physical segments. The leaf
/// end is fixed on the first read because a revision can span multiple commits.
pub struct Window {
    pub ranges: Vec<(AgentSessionId, Range<u64>)>,
    pub page: RecordPage,
}

impl Window {
    pub fn new(
        request: &TrajectoryPageRequest,
        revision: AgentRevision,
        mut segments: Vec<(AgentSessionId, u64)>,
    ) -> Result<Self, AgentHistoryStoreError> {
        let invalid =
            || AgentHistoryStoreError::InvalidCursor("invalid trajectory range or cursor".into());
        let q = &request.history;
        if !(1..=AGENT_TRANSCRIPT_PAGE_SIZE_MAX).contains(&q.page_size) {
            return Err(invalid());
        }
        // Bind the query without echoing the entire search text in both cursors.
        let search = request
            .search
            .as_ref()
            .map(|text| Sha256::digest(text.as_bytes()).into());
        let cursor = q
            .cursor
            .as_ref()
            .map(|s| serde_json::from_str::<Cursor>(s).map_err(|_| invalid()))
            .transpose()?;
        let (leaf, length) = segments.last_mut().ok_or_else(invalid)?;
        let end = request
            .end_ordinal
            .or_else(|| cursor.as_ref().map(|c| c.end))
            .unwrap_or(*length);
        if *leaf != q.session_id
            || end > *length
            || q.through_revision.is_some_and(|r| r != revision)
        {
            return Err(invalid());
        }
        *length = end;
        let mut total = 0u64;
        let mut anchor = None;
        for (source, length) in &segments {
            if let Some(c) = &cursor {
                if *source == c.source && c.ordinal < *length {
                    anchor = Some(total + c.ordinal);
                }
            }
            total = total.checked_add(*length).ok_or_else(invalid)?;
        }
        if let Some(c) = &cursor {
            if c.session != q.session_id
                || c.revision != revision
                || c.end != end
                || c.direction != q.direction
                || c.search != search
                || anchor.is_none()
            {
                return Err(invalid());
            }
        }
        let size = q.page_size as u64;
        let range = match q.direction {
            AgentHistorySortDirection::Descending => {
                let upper = anchor.unwrap_or(total);
                let mut lower = upper.saturating_sub(size);
                if let Some(start) = request.from_ordinal.filter(|_| cursor.is_none()) {
                    if start >= end {
                        return Err(invalid());
                    }
                    lower = lower.max(total - end + start);
                }
                lower..upper
            }
            AgentHistorySortDirection::Ascending => {
                let lower = anchor.map_or(0, |v| v + 1);
                lower..total.min(lower.saturating_add(size))
            }
        };
        let mut offset = 0;
        let mut ranges = Vec::new();
        for (id, length) in segments {
            let first = range.start.saturating_sub(offset);
            let last = length.min(range.end.saturating_sub(offset));
            if first < last {
                ranges.push((id, first..last));
            }
            offset += length;
        }
        let encode = |source, ordinal, direction| {
            serde_json::to_string(&Cursor {
                session: q.session_id,
                revision,
                end,
                direction,
                source,
                ordinal,
                search,
            })
            .map_err(|e| AgentHistoryStoreError::InvalidCursor(e.to_string()))
        };
        let older = ranges
            .first()
            .filter(|_| range.start > 0)
            .map(|(id, r)| encode(*id, r.start, AgentHistorySortDirection::Descending))
            .transpose()?;
        let newer = ranges
            .last()
            .filter(|_| range.end < total)
            .map(|(id, r)| encode(*id, r.end - 1, AgentHistorySortDirection::Ascending))
            .transpose()?;
        Ok(Self {
            ranges,
            page: RecordPage {
                revision,
                end,
                older,
                newer,
                records: Vec::new(),
            },
        })
    }
}
