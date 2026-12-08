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
fn label(filter: SessionFilter) -> String {
    format!(" {} ", filter.label())
}

/// The row that introduces the tabs, as Codex's toolbar names its filter.
const INTRODUCTION: &str = "Filter: ";

/// The tabs on their own row of `area`: the introduction, then each tab, the
/// selected one underlined as Codex's active one is. The pointer's targets
/// come back, so a click can pick a filter.
pub(crate) fn render(selected: SessionFilter, area: Rect, buf: &mut Buffer) -> Vec<TabHit> {
    let row = Rect { height: 1, ..area };
    let introduction = Span::from(INTRODUCTION).dim();
    let mut x = area.x + INTRODUCTION.width() as u16;
    introduction.render(
        Rect {
            width: INTRODUCTION.width() as u16,
            ..row
        },
        buf,
    );
    let mut hits = Vec::new();
    for filter in SessionFilter::ALL {
        let text = label(filter);
        let width = text.width() as u16;
        if x + width > area.right() {
            break;
        }
        let span = if filter == selected {
            Span::from(text).bold().underlined()
        } else {
            Span::from(text).dim()
        };
        let cell = Rect { x, width, ..area };
        Line::from(span).render(cell, buf);
        hits.push(TabHit { area: cell, filter });
        x += width + 1;
    }
    hits
}
