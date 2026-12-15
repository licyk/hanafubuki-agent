// Modified from OpenAI Codex 57a808a392 (Apache-2.0).
// Modified from OpenAI Codex cf3ff1530d82 (Apache-2.0).

//! The panes in fullscreen (Codex's `app/side_pane.rs`, `app/pane_motion.rs`
//! and `app/workspace_hud.rs`): the selected agent on the left and the
//! side conversation docked on the right, a single row for its tabs and a
//! divider between them, which the pointer drags and the panes' keys
//! move; while the leader waits for its second key, a box lists them.
//! Narrower than [`SPLIT_MIN_WIDTH`], zoomed, or without a side pane, the
//! focused pane fills the screen.

#[cfg(test)]
mod tests;

use crate::split_pane::{paint_divider, Edge, Split};

use std::time::Instant;

use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::{Position, Rect};
use ratatui::style::Stylize;
use ratatui::text::Line;
use ratatui::widgets::{Clear, Widget};

use super::keys::{hint, hud_entries};
use super::{Focus, Workspace, WorkspaceEvent};
use crate::app::App;
use crate::app_event::AppEvent;
use crate::keymap::{Action, KeyStroke};

/// The narrowest screen the panes share (Codex's).
pub(in crate::app) const SPLIT_MIN_WIDTH: u16 = 100;
/// The narrowest the side pane gets (Codex's).
const MIN_SIDE: u16 = 36;
/// The narrowest the main pane gets.
const MIN_MAIN: u16 = 64;

/// Where the panes are drawn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PaneLayout {
    pub(crate) screen: Rect,
    /// The focused conversation's transcript and chat.
    pub(crate) focused: Rect,
    /// The other conversation's, when both are shown.
    pub(crate) passive: Option<Rect>,
    pub(crate) divider: Option<Rect>,
    pub(crate) panel: Option<Rect>,
    pub(crate) strip: Option<Rect>,
    pub(crate) titles: Vec<(Rect, Line<'static>)>,
    pub(crate) back: Option<Rect>,
    /// Where a closed pane still sliding out is drawn.
    pub(crate) closing: Option<Rect>,
    pub(crate) restore: Option<Rect>,
    /// The leader's box.
    pub(crate) hud: Option<PaneKeys>,
}

impl Workspace {
    /// Whether a side pane should be shown: a docked or panel sidebar, or a
    /// second conversation. The slide follows this, so the pane it draws
    /// outlasts the setting turning off until the animation ends.
    pub(in crate::app) fn side_pane_open(&self) -> bool {
        self.sidebar.uses_fullscreen() || self.second.is_some()
    }

    pub(in crate::app) fn advance_pane_motion(&mut self, width: u16, now: Instant) -> (f64, bool) {
        let open = if width < SPLIT_MIN_WIDTH {
            self.sidebar.owns_input() || self.second_focused()
        } else {
            self.side_pane_open()
        };
        let animate = !self.zoomed
            && !self.side_divider.dragging()
            && (self.side_pane_open() || self.closing_pane.is_some());
        self.motion.advance(open, now, animate)
    }

    /// The split with `fraction` of the side pane's width drawn:
    /// the side pane slides open and shut, so a frame part-way through draws
    /// that share of it, and nothing once it reaches the main pane's edge.
    pub(super) fn split_panes_at(&self, screen: Rect, fraction: f64) -> Option<(Rect, Rect, Rect)> {
        if screen.width < SPLIT_MIN_WIDTH && !self.zoomed && screen.height > 0 {
            if !(self.side_pane_open() || self.closing_pane.is_some()) {
                return None;
            }
            let width = (f64::from(screen.width) * fraction).round() as u16;
            let side = Rect::new(screen.right() - width, screen.y, width, screen.height);
            let main = Rect {
                width: screen.width - width,
                ..screen
            };
            return Some((main, side, Rect::default()));
        }
        if self.zoomed
            || screen.width < SPLIT_MIN_WIDTH
            || screen.height == 0
            || (fraction <= 0.0 && !self.side_pane_open())
        {
            return None;
        }
        let split = self
            .side_split(screen)
            .slide(fraction.max(1.0 / f64::from(screen.width)));
        Some((split.left, split.right, split.divider))
    }

    fn side_split(&self, screen: Rect) -> Split {
        self.side_divider
            .split(screen, Edge::Right, screen.width / 3, MIN_SIDE, MIN_MAIN, 1)
    }

    /// Both sides of a moving edge use the width they have when fully
    /// exposed. A second simultaneous slide is relative to the full screen.
    pub(in crate::app) fn reading_widths(&self, screen: Rect, sliding: bool) -> (u16, u16) {
        let Some((main, side, _)) = self.split_panes_at(screen, 1.0) else {
            return (screen.width, screen.width);
        };
        let main = if sliding || !self.side_pane_open() {
            screen.width
        } else {
            main.width
        };
        (main, side.width)
    }

    /// The panes on `screen`; with no second conversation, the focused
    /// one fills it. `leader`: the leader waits for its second key, and a
    /// box lists the panes' keys.
    /// The panes on `screen`; `fraction` is how much of the side pane the
    /// slide has drawn (1: all of it).
    pub(crate) fn pane_layout(
        &self,
        screen: Rect,
        leader: Option<KeyStroke>,
        fraction: f64,
    ) -> PaneLayout {
        let mut layout = PaneLayout {
            screen,
            focused: screen,
            passive: None,
            divider: None,
            panel: None,
            strip: None,
            titles: Vec::new(),
            back: None,
            closing: None,
            restore: None,
            hud: None,
        };
        if self.sidebar.showing_panel() {
            self.sidebar_layout(&mut layout, fraction);
            if layout.strip.is_none() && !self.sidebar.owns_input() {
                layout.reserve_restore_header();
            }
            return layout;
        }
        let Some(second) = self.second.as_ref() else {
            // A closed pane still sliding out keeps the split: what it last
            // showed is drawn in it.
            if self.closing_pane.is_some() {
                if let Some((main, side, divider)) = self.split_panes_at(screen, fraction) {
                    layout.focused = main;
                    layout.divider = (!divider.is_empty()).then_some(divider);
                    layout.closing = Some(side);
                }
            }
            if let Some(child) = self.child.as_ref().filter(|_| screen.height > 1) {
                let (mut title, body) = split_title(layout.focused);
                if self.sidebar.hidden {
                    title.width = title.width.saturating_sub(5);
                }
                if let Some(keys) = crate::keymap::current().primary_label(Action::FocusPaneLeft) {
                    let back = crate::footer_hint::shortcut(&keys, "return");
                    let width = back.width() as u16;
                    if title.width > width + 1 {
                        let area = Rect::new(title.right() - width, title.y, width, 1);
                        layout.titles.push((area, back));
                        layout.back = Some(area);
                        title.width -= width + 1;
                    }
                }
                let text = format!(" Subagent {} · from {} ", child.title, child.parent_title);
                layout.titles.push((
                    title,
                    Line::from(text.bold().fg(crate::style::accent_color())),
                ));
                layout.focused = body;
            }
            if self.sidebar.hidden {
                if !layout.titles.is_empty() || layout.closing.is_some() {
                    layout.restore = Some(split_title(screen).0);
                } else {
                    layout.reserve_restore_header();
                }
            }
            return layout;
        };
        if let Some((main, side, divider)) = self.split_panes_at(screen, fraction) {
            layout.divider = (!divider.is_empty()).then_some(divider);
            (layout.focused, layout.passive) = if second.focus == Focus::Main {
                (main, (!side.is_empty()).then_some(side))
            } else {
                (side, (!main.is_empty()).then_some(main))
            };
        }
        if let Some(side) = if second.focus == Focus::Second {
            Some(&mut layout.focused)
        } else {
            layout.passive.as_mut()
        } {
            let (strip, body) = split_title(*side);
            layout.strip = Some(strip);
            *side = body;
        }
        if layout.strip.is_none() && !self.zoomed {
            layout.reserve_restore_header();
        }
        if let Some(leader) = leader {
            let split = layout.divider.is_some() || self.center_dock.resize.visible();
            let hints = hud_entries(leader, split, self.sidebar.uses_fullscreen());
            layout.hud = Some(pane_keys(layout.focused, hints));
        }
        layout
    }

    /// The title of `which` conversation's pane, or (scrollback mode) the
    /// line that says the interface switched to it.
    pub(super) fn banner(&self, which: Focus) -> Line<'static> {
        let text = match which {
            Focus::Main if self.child.is_some() => {
                let child = self.child.as_ref().unwrap();
                let back = hint(Action::FocusPaneLeft);
                format!(
                    "Subagent {} · from {} · Esc or {back} returns",
                    child.title, child.parent_title
                )
            }
            Focus::Main if self.second.is_some() => {
                format!("Main conversation · {} side", hint(Action::FocusPaneRight))
            }
            Focus::Main => "Main conversation".to_string(),
            Focus::Second
                if self
                    .second
                    .as_ref()
                    .is_some_and(|tab| tab.kind == super::side_tabs::TabKind::Agent) =>
            {
                "Subagent · read-only".to_owned()
            }
            Focus::Second if self.sidebar.uses_fullscreen() => "Side conversation".to_owned(),
            Focus::Second => format!(
                "Side conversation · {} or /close closes · Esc returns",
                hint(Action::HidePane)
            ),
        };
        Line::from(format!(" {text} ").bold().fg(crate::style::accent_color()))
    }

    /// The panes as drawn, for the pointer and the divider's keys.
    pub(crate) fn remember_layout(&mut self, layout: PaneLayout) {
        let split = layout
            .divider
            .filter(|_| self.side_pane_open())
            .map(|_| self.side_split(layout.screen))
            .filter(|s| Some(s.divider) == layout.divider);
        self.side_divider.bind(split);
        self.layout = Some(layout);
    }
}

impl PaneLayout {
    fn reserve_restore_header(&mut self) {
        if self.focused.width >= 4 && self.focused.height >= 2 {
            let (header, main) = split_title(self.focused);
            self.restore = Some(header);
            self.focused = main;
        }
    }
}

/// A pane's title row, and the rest.
pub(super) fn split_title(area: Rect) -> (Rect, Rect) {
    let title = Rect {
        height: area.height.min(1),
        ..area
    };
    let body = Rect {
        y: area.y.saturating_add(1),
        height: area.height.saturating_sub(1),
        ..area
    };
    (title, body)
}

fn pane_keys(
    area: Rect,
    hints: Vec<crate::footer_hint::Hint<crate::key_hint::KeyBinding>>,
) -> PaneKeys {
    let space = crate::bottom_pane::menu_surface_inset(area);
    let mut footer = crate::footer_hint::Footer::fit(hints, space.width, space.height);
    let height = footer.height() + (area.height - space.height);
    let area = Rect { height, ..area };
    let lines = std::mem::take(&mut footer.lines);
    let hits = footer.into_hits(crate::bottom_pane::menu_surface_inset(area));
    PaneKeys { area, lines, hits }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PaneKeys {
    area: Rect,
    lines: Vec<Line<'static>>,
    pub(crate) hits: Vec<(Rect, crate::key_hint::KeyBinding)>,
}

/// The titles, the divider and the leader's box over the panes.
pub(crate) fn paint_chrome(buf: &mut Buffer, layout: &PaneLayout, dragging: bool) {
    for (area, title) in &layout.titles {
        Clear.render(*area, buf);
        title.clone().render(*area, buf);
    }
    if let Some(divider) = layout.divider {
        paint_divider(divider, buf, dragging);
    }
    if let Some(hud) = &layout.hud {
        Clear.render(hud.area, buf);
        let space = crate::bottom_pane::render_menu_surface(hud.area, buf);
        for (line, row) in hud.lines.iter().zip(space.rows()) {
            line.clone().render(row, buf);
        }
    }
}

impl App {
    /// The pointer on the panes: the divider dragged, a click in the other
    /// pane focusing it. `true` when it was theirs.
    pub(crate) fn handle_workspace_mouse(&mut self, mouse: MouseEvent) -> bool {
        let workspace = &mut self.workspace;
        let Some(layout) = workspace.layout.clone() else {
            return false;
        };
        let at = Position::new(mouse.column, mouse.row);
        match mouse.kind {
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown
                if layout.passive.is_some_and(|passive| passive.contains(at)) =>
            {
                if let Some(parked) = workspace.parked_mut() {
                    parked
                        .transcript_view
                        .handle_mouse(mouse, &parked.transcript_cells);
                }
            }
            MouseEventKind::Down(MouseButton::Left)
                if layout.passive.is_some_and(|passive| passive.contains(at)) =>
            {
                self.app_event_tx
                    .send(AppEvent::Workspace(WorkspaceEvent::FocusOther));
            }
            _ => return false,
        }
        self.schedule_frame(Instant::now());
        true
    }
}
