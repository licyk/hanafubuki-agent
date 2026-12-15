//! What a model list shows under its rows, `/model`'s and the Provider
//! page's alike: while something is listed, the moving loading line, else
//! what was said in its place; then the notes (the selected model's facts
//! with their sources, the keys), wrapped to the width.

use crate::footer_hint::Footer;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::KeyCode;
use ratatui::layout::Rect;
use ratatui::text::Line;

use crate::bottom_pane::LoadingLine;
use crate::render::renderable::Renderable;
use crate::wrapping::word_wrap_lines;

/// What the line under the list is.
pub(crate) enum Status {
    /// Something is still listed: the moving loading line.
    Loading(String),
    /// Nothing more will be.
    Said(String),
}

/// The selected row's detail, when it has one, and the keys.
#[derive(Default)]
pub(crate) struct Notes {
    pub(crate) detail: Option<String>,
    pub(crate) hint: String,
}

/// The lines under the list at `width`: the status, then the notes,
/// wrapped. The loading line is built only when `draw`ing, since building
/// it asks for the next frame; measuring counts a blank line in its place.
pub(crate) fn footer(
    loading: &LoadingLine,
    status: Option<Status>,
    notes: Notes,
    width: u16,
    height: u16,
    draw: bool,
) -> Footer<KeyCode> {
    let width = width.saturating_sub(2);
    let hints = crate::key_hint::fit_controls(&notes.hint, width, height);
    let mut lines = Vec::new();
    let remaining = usize::from(height).saturating_sub(hints.lines.len());
    if remaining != 0 {
        let wrap = |text| word_wrap_lines([Line::from(text)], usize::from(width.max(1)));
        match status {
            Some(Status::Loading(text)) if draw => lines.push(loading.line(&text)),
            Some(Status::Loading(_)) => lines.push(Line::default()),
            Some(Status::Said(text)) => lines.extend(wrap(text)),
            None => {}
        }
        if let Some(detail) = notes.detail {
            lines.extend(wrap(detail));
        }
        lines.truncate(remaining);
    }
    let mut result = Footer::plain(lines);
    result.stack(hints);
    result
}

/// `body`, with `footer` on the lines under it.
pub(crate) fn render_footed(
    body: &dyn Renderable,
    footer: Footer<KeyCode>,
    area: Rect,
    buf: &mut Buffer,
    buttons: &crate::bottom_pane::ActionButtons,
) {
    let body_area = buttons.render(area, buf, 2, footer);
    body.render(body_area, buf);
}
