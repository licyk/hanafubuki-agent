// Modified from OpenAI Codex cf3ff1530d82 (Apache-2.0).

//! Shared confirmation overlay for full-screen views and the sidebar.
use crate::footer_hint::{shortcut, HintLine};
use ratatui::{
    buffer::Buffer,
    layout::Rect,
    style::Stylize,
    text::Line,
    widgets::{Clear, Widget},
};

pub(crate) fn paint(
    area: Rect,
    buf: &mut Buffer,
    question: &str,
    about: &str,
    labels: [&str; 2],
    accepted: bool,
) -> [Rect; 2] {
    let width = area.width.min(72);
    let columns = usize::from(width.saturating_sub(4).max(1));
    let title = textwrap::wrap(question, columns);
    let detail = if about.is_empty() {
        vec![]
    } else {
        textwrap::wrap(about, columns)
    };
    let hints = HintLine::wrapped(
        [
            shortcut("↑/↓", "choose"),
            shortcut("enter", "confirm"),
            shortcut("esc", "cancel"),
        ],
        columns as u16,
    );
    let height = (title.len() + detail.len() + 6 + hints.len()).min(area.height as usize) as u16;
    let modal = Rect::new(
        area.x + (area.width - width) / 2,
        area.y + (area.height - height) / 2,
        width,
        height,
    );
    Clear.render(modal, buf);
    let body = crate::bottom_pane::render_menu_surface(modal, buf);
    if body.height < 4 {
        Line::from("Resize to review · Esc to cancel").render(body, buf);
        return Default::default();
    }
    let mut rows = body.rows();
    let count = hints.len().min(usize::from(body.height - 3));
    for hint in hints.into_iter().take(count).rev() {
        hint.line.render(rows.next_back().unwrap(), buf);
    }
    let yes = rows.next_back().unwrap();
    let no = rows.next_back().unwrap();
    for (row, line) in rows.zip(
        title
            .into_iter()
            .map(|s| Line::from(s).bold())
            .chain(detail.into_iter().map(|s| Line::from(s).dim())),
    ) {
        line.render(row, buf);
    }
    let buttons = [no, yes];
    for (i, (rect, label)) in buttons.into_iter().zip(labels).enumerate() {
        if i == usize::from(accepted) {
            Line::from(format!("› {label}"))
                .style(crate::style::selection_style())
                .render(rect, buf);
        } else {
            Line::from(format!("  {label}")).render(rect, buf);
        }
    }
    buttons
}
