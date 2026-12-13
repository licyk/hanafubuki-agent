use super::*;
use ratatui::crossterm::event::{KeyCode, MouseButton, MouseEventKind};

impl View {
    pub(in crate::plugins::trajectory) fn chart_key(&mut self, code: KeyCode) {
        let selected = self.visible.get(self.selected).copied();
        let t = &mut self.timeline;
        match code {
            KeyCode::Char('m') => {
                t.mode = match t.mode {
                    Mode::Sequence => Mode::Real,
                    Mode::Real => Mode::Active,
                    Mode::Active => Mode::Sequence,
                };
                t.window = None;
                t.rebuild(&self.entries, self.live.as_ref());
            }
            KeyCode::Char('v') => {
                if let Some(raw) = selected {
                    if let Some(range) = t.range.as_mut().filter(|s| s.extending) {
                        range.extending = false;
                    } else {
                        t.select(&self.entries, raw, raw, true);
                    }
                    self.follow = false;
                }
            }
            KeyCode::Char('+' | '=' | '-') => {
                let center = t
                    .spans
                    .iter()
                    .find(|s| Some(s.raw) == selected)
                    .map(|s| s.start);
                t.zoom(code != KeyCode::Char('-'), center);
                self.follow = false;
            }
            KeyCode::Char('h' | 'l') => {
                t.pan(code == KeyCode::Char('l'));
                self.follow = false;
            }
            KeyCode::Char('0') => {
                t.window = None;
                t.plot = Rect::default();
                t.clear_range();
            }
            _ => {}
        }
    }

    pub(in crate::plugins::trajectory) fn chart_mouse(
        &mut self,
        point: Position,
        kind: MouseEventKind,
    ) -> bool {
        let t = &mut self.timeline;
        if kind == MouseEventKind::Up(MouseButton::Left) && t.drag.take().is_some() {
            return true;
        }
        let point = if t.drag.is_some()
            && kind == MouseEventKind::Drag(MouseButton::Left)
            && !t.plot.is_empty()
        {
            Position::new(
                point.x.clamp(t.plot.x, t.plot.right() - 1),
                point.y.clamp(t.plot.y, t.plot.bottom() - 1),
            )
        } else {
            point
        };
        if !t.plot.contains(point) {
            return false;
        }
        let hit = t.hit(point).filter(|i| *i < self.entries.len());
        match kind {
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown => {
                let domain = t.domain();
                let slot = scale(
                    u64::from(point.x - t.plot.x),
                    domain.end.saturating_sub(domain.start),
                    u64::from(t.plot.width),
                );
                t.zoom(
                    kind == MouseEventKind::ScrollUp,
                    Some(domain.start.saturating_add(slot)),
                );
                self.follow = false;
            }
            MouseEventKind::Down(MouseButton::Left) => {
                t.clear_range();
                t.drag = hit;
                if let Some(raw) = hit {
                    self.locate(raw);
                }
            }
            MouseEventKind::Drag(MouseButton::Left) => {
                if let Some(first) = t.drag {
                    let last = hit.or_else(|| t.closest(point));
                    if let Some(last) = last.filter(|i| *i < self.entries.len()) {
                        t.select(&self.entries, first, last, false);
                        self.locate(last);
                    }
                }
            }
            _ => {}
        }
        true
    }
}

impl Timeline {
    pub(in crate::plugins::trajectory) fn cancel_drag(&mut self) {
        self.drag = None;
    }
    fn closest(&self, point: Position) -> Option<usize> {
        let x = usize::from(point.x - self.plot.x);
        self.cells
            .iter()
            .enumerate()
            .filter_map(|(i, raw)| Some(((i % usize::from(self.plot.width)).abs_diff(x), (*raw)?)))
            .min_by_key(|p| p.0)
            .map(|p| p.1)
    }
}
