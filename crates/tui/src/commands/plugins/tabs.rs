// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! The plugin browser's tab line, drawn as the settings center's tabs are:
//! the tab shown in reverse, the others dim, each over the cells it was
//! drawn on so a click can choose it.

use std::cell::RefCell;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::text::Span;

use super::pages::Tab;
use crate::agent_bridge::PluginsState;

/// Where the tab line drew each tab, for the pointer.
pub(super) type TabHits = RefCell<Vec<(Rect, Tab)>>;

pub(super) fn paint(
    state: &PluginsState,
    active: Tab,
    area: Rect,
    buf: &mut Buffer,
) -> Vec<(Rect, Tab)> {
    let labels = Tab::ALL.map(|tab| {
        let count = match tab {
            Tab::Installed => state.packages.len(),
            Tab::Marketplaces => state.marketplaces.len(),
            Tab::BuiltIn => state.builtins.len(),
        };
        let name = tab.label();
        let label = format!(" {name} ({count}) ");
        let text = if label.trim().len() > usize::from(area.width) {
            name.to_string()
        } else {
            label
        };
        (tab, Span::raw(text))
    });
    crate::section_tabs::paint(area, buf, &labels, active, 1)
}
