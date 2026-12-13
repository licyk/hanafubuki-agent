// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! The plugin browser's tab line, drawn as the settings center's tabs are:
//! the tab shown in reverse, the others dim, each over the cells it was
//! drawn on so a click can choose it.

use std::cell::RefCell;
use std::rc::Rc;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::text::Span;

use super::pages::Tab;
use crate::agent_bridge::PluginsState;
use crate::render::renderable::Renderable;

/// Where the tab line drew each tab, for the pointer.
pub(super) type TabHits = Rc<RefCell<Vec<(Rect, Tab)>>>;

pub(super) struct Tabs {
    labels: Vec<(Tab, Span<'static>)>,
    active: Tab,
    hits: TabHits,
}

impl Tabs {
    pub(super) fn new(state: &PluginsState, active: Tab, hits: &TabHits) -> Self {
        let labels = Tab::ALL
            .into_iter()
            .map(|tab| {
                let count = match tab {
                    Tab::Installed => state.packages.len(),
                    Tab::Marketplaces => state.marketplaces.len(),
                    Tab::BuiltIn => state.builtins.len(),
                };
                (tab, Span::raw(format!(" {} ({count}) ", tab.label())))
            })
            .collect();
        Self {
            labels,
            active,
            hits: hits.clone(),
        }
    }
}

impl Renderable for Tabs {
    fn render(&self, area: Rect, buf: &mut Buffer) {
        *self.hits.borrow_mut() =
            crate::section_tabs::paint(area, buf, &self.labels, self.active, 1);
    }

    fn desired_height(&self, _width: u16) -> u16 {
        1
    }
}
