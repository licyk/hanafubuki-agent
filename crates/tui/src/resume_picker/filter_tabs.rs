// Modified from OpenAI Codex rust-v0.93.0 (Apache-2.0).

//! The filter above the resume list as two tabs: the working directory's
//! sessions, or every workspace's. The tabs take a row of their own, under
//! the title, as Codex's picker's toolbar does; a tab is clicked with the
//! pointer and still moved between with the arrow keys.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Stylize as _;
use ratatui::text::Span;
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
    let full_width = labels_width();
    let mut tabs = area;
    if usize::from(area.width) >= INTRODUCTION.width() + full_width {
        Span::from(INTRODUCTION).dim().render(area, buf);
        tabs.x += INTRODUCTION.width() as u16;
        tabs.width -= INTRODUCTION.width() as u16;
    }
    let labels = SessionFilter::ALL.map(|filter| {
        let name = if usize::from(tabs.width) >= full_width {
            filter.label()
        } else {
            match filter {
                SessionFilter::Cwd => "Dir",
                SessionFilter::All => "All",
            }
        };
        (filter, Span::raw(format!(" {name} ")))
    });
    crate::section_tabs::paint(tabs, buf, &labels, selected, 1)
        .into_iter()
        .map(|(area, filter)| TabHit { area, filter })
        .collect()
}
