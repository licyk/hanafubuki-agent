use super::*;
use crate::{AgentToolCallDisplay, AgentToolDisplay};

#[cfg(test)]
mod tests;

pub(super) fn describe_result(row: &mut TrajectoryRow, output: &crate::ToolOutput) {
    row.status = Some(if output.is_error {
        RowStatus::Failed
    } else {
        RowStatus::Completed
    });
    let Some(data) = hanafubuki_agent_contracts::structured_output(output) else {
        return;
    };
    if data.get("type").and_then(|v| v.as_str()) == Some("unified_exec") {
        row.elapsed_ms = data.get("wallTimeMs").and_then(|v| v.as_u64());
        row.historical_timing = row.elapsed_ms.map(|_| HistoricalTiming::Command);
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

pub(super) fn settle_result(
    row: &mut TrajectoryRow,
    header: &crate::trajectory::records::Header,
    measurement: Option<crate::trajectory::ToolSample>,
) {
    if let Some(tool) = measurement {
        row.status = Some(tool.status);
        row.step = Some(tool.step);
        row.started_ms = Some(tool.started_ms);
        row.elapsed_ms = Some(tool.elapsed_ms);
        row.historical_timing = None;
        row.tool = Some(tool);
        return;
    }

    if let Some((_, span)) = header
        .tool_spans
        .iter()
        .find(|(id, _)| Some(*id) == row.item_id)
    {
        row.started_ms = Some(span.started_ms);
        row.elapsed_ms = Some(span.elapsed_ms);
        row.historical_timing = Some(HistoricalTiming::Activity);
    }
    // A terminal commit fills pending calls with synthetic interrupted outputs,
    // including when the user explicitly cancelled the turn.
    if let Some((_, phase, _)) = header.ended.filter(|(turn, _, _)| Some(*turn) == row.turn) {
        row.status = Some(match phase {
            crate::AgentTurnPhase::Cancelled => RowStatus::Cancelled,
            _ => RowStatus::Interrupted,
        });
    }
}

impl Reader {
    /// Follow just the selected call across a page break, starting on
    /// its page. Never use the physical source as the requested session.
    pub(super) fn tool_detail(
        &self,
        request: &TrajectoryPageRequest,
        entry: &mut Fact,
    ) -> Result<Option<AgentToolCallDisplay>, AgentError> {
        let row = &entry.row;
        let Some(call_id) = row.call_id.as_deref() else {
            return Ok(None);
        };
        let id = request.history.session_id;
        let (side, _) = self.0.trajectory_state(id)?;
        let mut query = request.clone();
        let mut call = None;
        let mut output = None;
        let forward = row.kind == RowKind::Tool;
        loop {
            let Some(page) = self.0.read_record_page(&query, side)? else {
                let saved = self.0.tool_display_at(
                    id,
                    Some(row.key.source),
                    row.turn,
                    call_id,
                    query.history.through_revision,
                )?;
                if let Some((_, display)) = saved {
                    entry.input = display.subject.clone().unwrap_or_default();
                    set_output(entry, &display);
                    return Ok(Some(display));
                }
                return Ok(None);
            };
            let mut boundary = false;
            for record in page.records {
                if record.source != row.key.source {
                    continue;
                }
                if let (Some(step), Some(other)) = (row.step, record.header.step) {
                    if step != other {
                        boundary |= if forward {
                            record.ordinal > row.key.ordinal
                        } else {
                            record.ordinal < row.key.ordinal
                        };
                        continue;
                    }
                }
                for item in record.items {
                    if item.turn_id != row.turn {
                        boundary |= if forward {
                            record.ordinal > row.key.ordinal
                        } else {
                            record.ordinal < row.key.ordinal
                        };
                        continue;
                    }
                    match item.content {
                        ConversationItem::ToolCall {
                            call_id: wire,
                            namespace,
                            name,
                            arguments,
                            ..
                        } if wire == call_id
                            && record.ordinal <= row.key.ordinal
                            && (!forward || row.item_id == Some(item.item_id)) =>
                        {
                            call = Some((namespace, name, arguments));
                        }
                        ConversationItem::ToolOutput {
                            call_id: wire,
                            output: result,
                            display_metadata,
                            images,
                            truncation,
                            ..
                        } if wire == call_id
                            && record.ordinal >= row.key.ordinal
                            && (forward || row.item_id == Some(item.item_id))
                            && output.is_none() =>
                        {
                            output = Some((result, display_metadata, images, truncation));
                        }
                        _ => {}
                    }
                }
            }
            if boundary || call.is_some() && output.is_some() {
                break;
            }
            query.history.page_size = hanafubuki_agent_kernel::AGENT_TRANSCRIPT_PAGE_SIZE_MAX;
            query.end_ordinal = Some(page.end);
            query.history.direction = if forward {
                AgentHistorySortDirection::Ascending
            } else {
                AgentHistorySortDirection::Descending
            };
            query.history.cursor = if forward { page.newer } else { page.older };
            if query.history.cursor.is_none() {
                break;
            }
        }
        let Some((namespace, name, args)) = call else {
            return Ok(None);
        };
        let mut display = self.0.present_transcript_call(
            namespace.as_deref(),
            &name,
            &args,
            output.as_ref().map(|(out, metadata, ..)| (out, metadata)),
        );
        // Tool presenters choose the user-facing arguments. Do not export
        // raw handler arguments, which may contain private options.
        entry.input = display.subject.clone().unwrap_or_default();
        if let Some(patch) = patch_input(namespace.as_deref(), &name, &args) {
            entry.input = patch.to_owned();
        }
        if let Some((_, _, images, truncation)) = output {
            display = display.with_image_attachments(&images);
            entry.row.truncated |= truncation.is_some();
        }
        set_output(entry, &display);
        Ok(Some(display))
    }
}

fn set_output(entry: &mut Fact, display: &AgentToolCallDisplay) {
    if let Some(view) = display.display.as_ref() {
        entry.output = display_text(view);
        if let AgentToolDisplay::Command { truncated, .. }
        | AgentToolDisplay::FileRead { truncated, .. }
        | AgentToolDisplay::Listing { truncated, .. }
        | AgentToolDisplay::Search { truncated, .. }
        | AgentToolDisplay::WebPage { truncated, .. } = view
        {
            entry.row.truncated |= *truncated;
        }
    }
}
fn patch_input<'a>(
    namespace: Option<&str>,
    name: &str,
    args: &'a serde_json::Value,
) -> Option<&'a str> {
    if namespace.is_some() || name != "apply_patch" {
        return None;
    }
    args.get("input")
        .or_else(|| args.get("patch"))
        .and_then(serde_json::Value::as_str)
}

type SearchText = std::collections::HashMap<
    (
        crate::AgentSessionId,
        hanafubuki_agent_kernel::AgentHistoryItemId,
    ),
    String,
>;

impl Reader {
    /// Use the same presenter for search as for a selected result. Pair in
    /// memory while the page is available. Only an orphan at a page break
    /// needs the neighboring record lookup.
    pub(super) fn search_text<'a>(
        &self,
        items: impl Iterator<Item = (Option<u32>, &'a AgentHistoryItem)>,
    ) -> SearchText {
        let mut calls = std::collections::HashMap::new();
        let mut texts = SearchText::new();
        for (step, item) in items {
            let key = (item.source_session_id, item.item_id);
            let call_key = |id: &'a String| (item.source_session_id, item.turn_id, id.as_str());
            match &item.content {
                ConversationItem::ToolCall {
                    namespace,
                    name,
                    arguments,
                    call_id,
                    ..
                } => {
                    if let Some(text) = patch_input(namespace.as_deref(), name, arguments) {
                        texts.insert(key, text.to_string());
                    }
                    calls.insert(call_key(call_id), (step, namespace, name, arguments));
                }
                ConversationItem::ToolOutput {
                    call_id,
                    output,
                    display_metadata,
                    images,
                    ..
                } => {
                    if let Some((origin, namespace, name, arguments)) =
                        calls.remove(&call_key(call_id))
                    {
                        if step.zip(origin).is_some_and(|(a, b)| a != b) {
                            continue;
                        }
                        let shown = self
                            .0
                            .present_transcript_call(
                                namespace.as_deref(),
                                name,
                                arguments,
                                Some((output, display_metadata)),
                            )
                            .with_image_attachments(images);
                        if let Some(display) = shown.display {
                            texts.insert(key, display_text(&display));
                        }
                    }
                }
                _ => {}
            }
        }
        texts
    }

    pub(super) fn attach_search(
        &self,
        request: &TrajectoryPageRequest,
        entries: &mut [Fact],
        mut search: SearchText,
    ) -> Result<(), AgentError> {
        for entry in entries {
            if let Some(text) = entry
                .row
                .item_id
                .and_then(|id| search.remove(&(entry.row.key.source, id)))
            {
                if entry.row.kind == RowKind::Tool {
                    entry.input = text;
                } else {
                    entry.output = text;
                }
            } else if entry.row.kind == RowKind::Result {
                self.tool_detail(request, entry)?;
                entry.input.clear();
            }
        }
        Ok(())
    }
}

fn display_text(display: &AgentToolDisplay) -> String {
    match display {
        AgentToolDisplay::Command { output, .. } => output.clone(),
        AgentToolDisplay::FileRead { text, .. }
        | AgentToolDisplay::Text { text }
        | AgentToolDisplay::WebPage { text, .. } => text.clone(),
        AgentToolDisplay::Fields { rows } => rows
            .iter()
            .map(|(name, value)| format!("{name}  {value}"))
            .collect::<Vec<_>>()
            .join("\n"),
        other => serde_json::to_string_pretty(other).unwrap_or_default(),
    }
}
