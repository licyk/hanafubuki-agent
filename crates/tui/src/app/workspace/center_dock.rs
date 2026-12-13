// Modified from OpenAI Codex e03a040551 (Apache-2.0).
use crate::motion::PaneMotion;
use crate::split_pane::{Divider, Edge};
use ratatui::layout::Rect;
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
        self.area = frame.left;
        self.divider = frame.divider;
        (frame.right, sliding)
    }
}

#[cfg(test)]
mod tests;
