// Modified from OpenAI Codex rust-v0.93.0 (Apache-2.0).

//! The filter above the resume list as two tabs: the working directory's
//! sessions, or every workspace's. The tabs take a row of their own, under
//! the title, as Codex's picker's toolbar does; a tab is clicked with the
//! pointer and still moved between with the arrow keys.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Stylize as _;
use ratatui::text::{Line, Span};
use ratatui::widgets::Widget as _;
use unicode_width::UnicodeWidthStr;

use super::SessionFilter;

/// A tab as it is drawn: its cells, and what clicking it selects.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TabHit {
    pub(crate) area: Rect,
    pub(crate) filter: SessionFilter,
}

/// A tab's label with the padding that separates it from its neighbour, and
/// from the `Filter:` that introduces it.
fn labels_width() -> usize {
    SessionFilter::ALL
        .into_iter()
        .map(|f| f.label().width() + 2)
        .sum::<usize>()
        + 1
}

pub(super) fn inset(width: u16) -> u16 {
    let margin = crate::ui_consts::LIVE_PREFIX_COLS;
    if usize::from(width.saturating_sub(2 * margin)) >= INTRODUCTION.width() + labels_width() {
        margin
    } else {
        0
    }
}

/// The row that introduces the tabs, as Codex's toolbar names its filter.
const INTRODUCTION: &str = "Filter: ";

/// Draws the filter tabs and returns their pointer targets.
pub(crate) fn render(selected: SessionFilter, area: Rect, buf: &mut Buffer) -> Vec<TabHit> {
    let mut hits = Vec::new();
    if area.is_empty() {
        return hits;
    }
    let full_width = labels_width();
    let mut x = area.x;
    if usize::from(area.width) >= INTRODUCTION.width() + full_width {
        Span::from(INTRODUCTION).dim().render(area, buf);
        x += INTRODUCTION.width() as u16;
    }
    for filter in SessionFilter::ALL {
        let text = if usize::from(area.width) >= full_width {
            format!(" {} ", filter.label())
        } else if usize::from(area.width) >= " Dir   All ".width() {
            match filter {
                SessionFilter::Cwd => " Dir ".into(),
                SessionFilter::All => " All ".into(),
            }
        } else if filter == selected {
            match filter {
                SessionFilter::Cwd => "Dir".into(),
                SessionFilter::All => "All".into(),
            }
        } else {
            continue;
        };
        let width = text.width() as u16;
        if width > area.right().saturating_sub(x) {
            break;
        }
        let span = Span::styled(text, crate::style::section_tab_style(filter == selected));
        let cell = Rect { x, width, ..area };
        Line::from(span).render(cell, buf);
        hits.push(TabHit { area: cell, filter });
        x = cell.right().saturating_add(1);
    }
    hits
}
