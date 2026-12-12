use super::*;
use crate::{AgentToolCallDisplay, AgentToolDisplay};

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
                return Ok(saved.map(|(_, display)| display));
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
        if namespace.is_none() && name == "apply_patch" {
            if let Some(patch) = args
                .get("input")
                .or_else(|| args.get("patch"))
                .and_then(serde_json::Value::as_str)
            {
                entry.input = patch.into();
            }
        }
        if let Some((_, _, images, truncation)) = output {
            display = display.with_image_attachments(&images);
            entry.row.truncated |= truncation.is_some();
        }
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
        Ok(Some(display))
    }
}

pub(super) fn display_text(display: &AgentToolDisplay) -> String {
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
