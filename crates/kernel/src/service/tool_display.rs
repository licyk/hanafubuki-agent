//! How an interface shows a tool call of the history: its subject and its
//! display, from the tool's presenter. Computed when asked, never stored
//! or sent as an event: a display can be as large as the output.

use hanafubuki_agent_contracts::{AgentToolDisplayMetadata, RegistryService};
use hanafubuki_agent_tool_contracts::ToolOutput;
use serde_json::Value;

use super::tool_execution::user_shell_command_display;
use super::*;

/// The history items a [`AgentService::tool_display`] read takes at once.
const TOOL_DISPLAY_PAGE: usize = 64;

pub use hanafubuki_agent_session_types::AgentToolCallDisplay;

impl AgentService {
    /// How the call `call_id` of the session's history is shown, read back
    /// from the session's latest items; `None` when the history has no
    /// such call.
    pub fn tool_display(
        &self,
        session_id: AgentSessionId,
        call_id: &str,
    ) -> Result<Option<AgentToolCallDisplay>, AgentError> {
        self.tool_display_at(session_id, None, None, call_id, None)
            .map(|found| found.map(|(_, display)| display))
    }

    pub fn tool_display_at(
        &self,
        session_id: AgentSessionId,
        source_session_id: Option<AgentSessionId>,
        turn_id: Option<AgentTurnId>,
        call_id: &str,
        through_revision: Option<AgentRevision>,
    ) -> Result<Option<(bool, AgentToolCallDisplay)>, AgentError> {
        if through_revision.is_none()
            && source_session_id.is_none_or(|source| source == session_id)
            && super::tool_execution::is_user_shell_call_id(call_id)
        {
            if let Ok(cell) = self.session(session_id) {
                let record = cell.lock_after_persistence_blocking()?;
                if let Some(display) = record
                    .runtime
                    .turn
                    .as_ref()
                    .filter(|turn| turn_id.is_none_or(|id| turn.id == id))
                    .and_then(|turn| turn.shell_results.as_ref())
                    .and_then(|items| {
                        items
                            .iter()
                            .find_map(|item| user_shell_command_display(item, call_id))
                    })
                {
                    return Ok(Some((false, display)));
                }
            }
        }
        let mut output = None;
        let mut images = Vec::new();
        let mut request = AgentTranscriptPageRequest {
            session_id,
            page_size: TOOL_DISPLAY_PAGE,
            cursor: None,
            direction: AgentHistorySortDirection::Descending,
            through_revision,
        };
        loop {
            let page = self.read_transcript_page(request.clone())?;
            for item in page.items {
                if turn_id.is_some() && turn_id != item.turn_id
                    || source_session_id.is_some_and(|source| source != item.source_session_id)
                {
                    continue;
                }
                if let Some(display) = user_shell_command_display(&item.content, call_id) {
                    return Ok(Some((false, display)));
                }
                match item.content {
                    ConversationItem::ToolOutput {
                        call_id: id,
                        output: committed,
                        display_metadata,
                        images: committed_images,
                        ..
                    } if id == call_id => {
                        output = Some((committed, display_metadata));
                        images = committed_images;
                    }
                    ConversationItem::ToolCall {
                        call_id: id,
                        namespace,
                        name,
                        arguments,
                        ..
                    } if id == call_id => {
                        return Ok(Some((
                            output
                                .as_ref()
                                .is_some_and(|(out, _): &(ToolOutput, _)| out.is_error),
                            self.present_transcript_call(
                                namespace.as_deref(),
                                &name,
                                &arguments,
                                output.as_ref().map(|(output, metadata)| (output, metadata)),
                            )
                            .with_image_attachments(&images),
                        )));
                    }
                    _ => {}
                }
            }
            let Some(cursor) = page.older_cursor else {
                return Ok(None);
            };
            request.cursor = Some(cursor);
            request.through_revision = Some(page.through_revision);
        }
    }

    /// How a call with the model's `arguments` and its committed `output`
    /// (with the display metadata committed beside it) is shown, the call
    /// named as history records it (`namespace`, `name`). The presenter
    /// reads the arguments normalized against the schema of the tool
    /// registered under that name now, as a call of it would receive them,
    /// and the model's own when none is.
    pub fn present_tool_call(
        &self,
        namespace: Option<&str>,
        name: &str,
        arguments: &Value,
        output: Option<(&ToolOutput, &AgentToolDisplayMetadata)>,
    ) -> AgentToolCallDisplay {
        let tool = hanafubuki_agent_model_api::flattened_tool_call_name(namespace, name);
        let arguments = self.presented_arguments(&tool, arguments);
        let presenters = &self.inner.registries.tool_presenters;
        AgentToolCallDisplay {
            group: presenters.group(&tool),
            subject: presenters.subject(&tool, &arguments),
            display: output
                .map(|(output, metadata)| presenters.display(&tool, &arguments, output, metadata)),
        }
    }

    /// Preserve the complete shell command for the transcript detail view.
    pub fn present_transcript_call(
        &self,
        namespace: Option<&str>,
        name: &str,
        arguments: &Value,
        output: Option<(&ToolOutput, &AgentToolDisplayMetadata)>,
    ) -> AgentToolCallDisplay {
        let mut display = self.present_tool_call(namespace, name, arguments, output);
        if hanafubuki_agent_model_api::flattened_tool_call_name(namespace, name) == "exec_command" {
            if let Some(command) = arguments.get("cmd").and_then(Value::as_str) {
                display.subject = Some(command.to_owned());
            }
        }
        display
    }

    fn presented_arguments(&self, tool: &str, arguments: &Value) -> Value {
        let snapshot = self.inner.registries.tools.registry().snapshot();
        let schema = snapshot
            .items()
            .map(|handler| handler.descriptor())
            .find(|descriptor| descriptor.name.flattened_alias() == tool)
            .map(|descriptor| &descriptor.input_schema);
        match schema {
            Some(schema) if arguments.is_object() => {
                crate::tool_catalog::normalize_tool_arguments(schema, arguments)
            }
            _ => arguments.clone(),
        }
    }
}

pub fn user_shell_display(item: &ConversationItem) -> Option<AgentToolCallDisplay> {
    let ConversationItem::UserShellCommand { call_id, .. } = item else {
        return None;
    };
    user_shell_command_display(item, call_id)
}
