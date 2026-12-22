// Modified from OpenAI Codex e03a040551 (Apache-2.0).
use crate::motion::PaneMotion;
use crate::split_pane::{Divider, Edge};
use ratatui::layout::Rect;
use ratatui::style::Stylize;
use ratatui::widgets::Widget;
use std::time::Instant;

#[derive(Default)]
pub(in crate::app) struct CenterDock {
    pub(in crate::app) open: bool,
    pub(in crate::app) focused: bool,
    pub(in crate::app) resize: Divider,
    pub(in crate::app) details: crate::split_pane::PaneWidth,
    pub(in crate::app) inner_focus: bool,
    motion: PaneMotion,
    pub(in crate::app) area: Rect,
    content_width: u16,
    pub(in crate::app) divider: Rect,
    pub(in crate::app) toggle: Rect,
    pub(in crate::app) press: crate::interaction::Press<bool>,
}

impl CenterDock {
    pub(in crate::app) fn layout(&mut self, screen: Rect, now: Instant) -> (Rect, bool) {
        let wide = screen.width >= 86;
        let target = self.open && (wide || self.focused);
        let (fraction, sliding) = self.motion.advance(target, now, !self.resize.dragging());
        let split = if wide {
            self.resize.split(screen, Edge::Left, 36, 24, 48, 2)
        } else {
            self.resize
                .split(screen, Edge::Left, screen.width, screen.width, 0, 0)
        };
        self.resize
            .bind((target && wide && !sliding).then_some(split));
        let frame = split.slide(fraction);
        self.content_width = split.left.width;
        self.area = frame.left;
        self.divider = frame.divider;
        (frame.right, sliding)
    }
}

pub(in crate::app) struct CenterFrame<'a> {
    pub(super) dock: &'a mut CenterDock,
    pub(super) center: Option<&'a mut crate::agents_center::AgentsCenter>,
}

impl CenterFrame<'_> {
    pub(in crate::app) fn paint(
        self,
        frame: &mut crate::custom_terminal::Frame<'_>,
        toggle: Option<Rect>,
        sliding: bool,
        can_resize: bool,
    ) {
        let dock = self.dock;
        let area = dock.area;
        let buf = &mut *frame.buffer;
        dock.toggle = if let Some(center) = self.center.filter(|_| !area.is_empty()) {
            let handle = dock.resize.visible();
            center.resizable_dock = handle;
            crate::motion::Viewport::new(area, dock.content_width).paint(buf, |area, buf| {
                center.render(area, buf, super::now_millis())
            });
            let exclusive = dock.focused && center.exclusive();
            if exclusive {
                frame.hover_targets.clear();
                frame.suppress_link_hover = true;
            }
            if dock.open && !sliding && (can_resize || exclusive) {
                center.hover_targets(&mut frame.hover_targets);
            } else {
                center.divider.bind(None);
            }
            crate::split_pane::paint_divider(dock.divider, buf, dock.resize.dragging());
            if can_resize && handle {
                frame.hover_targets.push(dock.divider);
                if let Some(inner) = center.divider.region().filter(|_| dock.focused) {
                    let active = if dock.inner_focus {
                        inner
                    } else {
                        dock.divider
                    };
                    let x = active.x + (active.width - 1) / 2;
                    "↔".bold().render(Rect::new(x, active.y, 1, 1), buf);
                }
            }
            let rect = Rect::new(area.x, area.y, area.width.min(2), 1);
            "‹".bold().render(rect, buf);
            rect
        } else if let Some(rect) = toggle {
            "☰".dim().render(rect, buf);
            rect
        } else {
            Rect::default()
        };
        if can_resize && !dock.toggle.is_empty() {
            frame.hover_targets.push(dock.toggle);
        }
    }
}

#[cfg(test)]
mod tests;
