//! Render committed collaboration results alongside the read-only picker.
use super::{text, Extent, ToolCall, View};
use crate::text_formatting::strip_terminal_controls;
use hanafubuki_agent_contracts::AgentThreadTarget;

pub(super) fn view(
    call: &ToolCall,
    failed: bool,
    targets: &[AgentThreadTarget],
    details: &[String],
    extent: Extent,
) -> View {
    let mut lines = vec!["[View progress]  /threads".to_string()];
    for target in targets {
        lines.push(strip_terminal_controls(&format!(
            "{} · {}",
            target.label, target.status
        )));
        if let Some(id) = &target.operation_id {
            lines.push(strip_terminal_controls(&format!("Operation {id}")));
        }
    }
    lines.extend(details.iter().flat_map(|detail| {
        strip_terminal_controls(detail)
            .lines()
            .map(str::to_owned)
            .collect::<Vec<_>>()
    }));
    text::view(call, failed, lines, extent)
}
