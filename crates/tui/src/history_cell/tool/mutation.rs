//! A move or a delete (`move_path`, `delete_path`): `Moved a → b`,
//! `Deleted x (-10)`, with nothing more to show.

use hanafubuki_agent_contracts::AgentMutationKind;
use ratatui::style::Stylize;

use super::{ToolCall, View};

/// A delete's `removed_lines` counts the lines of a text file it removed;
/// a moved path, or one that was not text, has none.
pub(super) fn view(
    call: &ToolCall,
    kind: AgentMutationKind,
    paths: &[String],
    removed_lines: Option<usize>,
) -> View {
    let verb = match kind {
        AgentMutationKind::Moved => "Moved",
        AgentMutationKind::Deleted => "Deleted",
    };
    let mut title = vec![
        verb.bold(),
        " ".into(),
        call.subject_or(&paths.join(" → ")).into(),
    ];
    if let Some(lines) = removed_lines {
        title.extend([" (".into(), format!("-{lines}").red(), ")".into()]);
    }
    View::title(title, false)
}
