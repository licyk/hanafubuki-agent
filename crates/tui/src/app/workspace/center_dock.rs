// Modified from OpenAI Codex e03a040551 (Apache-2.0).
use super::pane_motion::PaneMotion;
use ratatui::layout::Rect;
use std::time::Instant;

#[derive(Default)]
pub(in crate::app) struct CenterDock {
    pub(in crate::app) open: bool,
    pub(in crate::app) focused: bool,
    pub(super) dragging: bool,
    pub(super) preferred: Option<u16>,
    motion: PaneMotion,
    pub(in crate::app) area: Rect,
    pub(in crate::app) divider: Rect,
    pub(in crate::app) toggle: Rect,
}

impl CenterDock {
    pub(in crate::app) fn layout(&mut self, screen: Rect, now: Instant) -> (Rect, bool) {
        let wide = screen.width >= 86;
        let target = self.open && (wide || self.focused);
        let (fraction, sliding) = self.motion.advance(target, now, !self.dragging);
        let preferred = if wide {
            self.preferred.unwrap_or(36).clamp(24, screen.width - 50)
        } else {
            screen.width
        };
        let width = (f64::from(preferred) * fraction).round() as u16;
        self.area = Rect { width, ..screen };
        let gap = if wide && width > 0 { 2 } else { 0 };
        self.divider = Rect::new(self.area.right(), screen.y, gap, screen.height);
        let chat = Rect::new(
            self.divider.right(),
            screen.y,
            screen.width - width - gap,
            screen.height,
        );
        (chat, sliding)
    }
}

#[cfg(test)]
mod tests;
