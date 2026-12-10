// Modified from OpenAI Codex e03a040551 (Apache-2.0).

use std::io::{self, Write};
use std::time::Instant;

use ratatui::backend::Backend;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::widgets::{Clear, Widget};

use super::super::{Focus, PaneSnapshot};
use super::{strip, App, Page, Sidebar, Tab, TabTarget};
use crate::tui::Tui;

impl Sidebar {
    /// Paint and hit-test the same three columns as the hide button.
    pub(in crate::app) fn paint_restore(&mut self, header: Option<Rect>, buf: &mut Buffer) {
        self.strip.clear();
        let Some(header) = header else { return };
        if header.width < 4 || header.is_empty() {
            return;
        }
        let rect = Rect::new(header.right() - 4, header.y, 3, 1);
        Clear.render(rect, buf);
        strip::paint_toggle(
            true,
            rect,
            self.pointer.is_some_and(|p| rect.contains(p)),
            buf,
        );
        self.strip.push((TabTarget::Restore, rect));
    }
}

impl App {
    /// Take the actual right pane, including its tab strip, only when it closes.
    pub(in crate::app) fn capture_closing_sidebar<B: Backend<Error = io::Error> + Write>(
        &mut self,
        tui: &Tui<B>,
    ) {
        let Some(layout) = self
            .workspace
            .layout
            .as_ref()
            .filter(|layout| layout.divider.is_some())
        else {
            return;
        };
        let Some(strip) = layout.strip else { return };
        let buffer = tui.terminal.previous_buffer();
        let area = Rect {
            x: strip.x,
            width: strip.width,
            ..layout.screen
        }
        .intersection(buffer.area);
        if !area.is_empty() {
            self.workspace.closing_pane = Some(PaneSnapshot::take(area, buffer));
        }
    }

    pub(in crate::app) fn hide_sidebar<B: Backend<Error = io::Error> + Write>(
        &mut self,
        tui: &mut Tui<B>,
    ) {
        self.capture_closing_sidebar(tui);
        if let Some(tab) = self
            .active_sidebar_agent()
            .map(Tab::Agent)
            .or_else(|| self.active_sidebar_chat().map(Tab::Chat))
        {
            self.workspace.sidebar.select(Some(tab));
        }
        self.workspace.sidebar.hidden = true;
        self.hide_side_chat(tui);
        self.leave_panel(tui);
        self.workspace.zoomed = false;
        self.schedule_frame(Instant::now());
    }

    pub(super) fn restore_sidebar<B: Backend<Error = io::Error> + Write>(
        &mut self,
        tui: &mut Tui<B>,
    ) {
        if self.workspace.sidebar.showing_panel() {
            self.workspace.sidebar.focused = true;
        } else if self.workspace.second.is_some() {
            self.set_focus(tui, Focus::Second);
        } else if let Some(tab) = self.workspace.sidebar.active.clone().filter(|tab| {
            self.workspace.sidebar.hidden
                && match tab {
                    Tab::Agent(id) => self
                        .workspace
                        .sidebar_agents
                        .iter()
                        .any(|agent| agent.session_id == *id),
                    _ => self
                        .workspace
                        .sidebar
                        .tabs
                        .iter()
                        .any(|(open, _)| open == tab),
                }
        }) {
            self.choose_tab(tui, tab);
        } else if self.workspace.sidebar.hidden && self.workspace.sidebar.active.is_none() {
            self.enter_panel(tui, Page::Chooser);
            self.request_sidebar_sessions();
        } else {
            self.open_sidebar(tui);
        }
    }
}
