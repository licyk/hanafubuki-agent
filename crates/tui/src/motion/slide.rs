//! A right-hand layer moves over a stable body. It is laid out at its
//! reading width. Only its visible columns and their targets move.

use super::{PaneMotion, PaneSnapshot};
use ratatui::{
    buffer::Buffer,
    layout::Rect,
    widgets::{Clear, Widget},
};
use std::time::Instant;

#[derive(Default)]
pub(crate) struct Slide {
    motion: PaneMotion,
    fraction: f64,
    open: bool,
    moving: bool,
    full: Rect,
    // Previous body on the way in, last visible part of the layer on the way out.
    still: Option<PaneSnapshot>,
}

impl Slide {
    pub(crate) fn advance(
        &mut self,
        open: bool,
        now: Instant,
        previous: Option<&Buffer>,
        behind: Rect,
    ) {
        let changed = open != self.open;
        let leaving = self.visible(self.full);
        self.open = open;
        (self.fraction, self.moving) = self.motion.advance(open, now, previous.is_some());
        if !self.moving {
            self.still = None;
        } else if changed {
            self.still = previous.and_then(|buf| {
                let area = if open { behind } else { leaving }.intersection(buf.area);
                (!area.is_empty()).then(|| PaneSnapshot::take(area, buf))
            });
        }
    }

    pub(crate) fn moving(&self) -> bool {
        self.moving
    }

    pub(crate) fn closing(&self) -> bool {
        !self.open && self.moving
    }

    pub(crate) fn fraction(&self) -> f64 {
        self.fraction
    }

    pub(crate) fn visible(&self, area: Rect) -> Rect {
        let width = (self.fraction * f64::from(area.width)).round() as u16;
        Rect {
            x: area.right() - width,
            width,
            ..area
        }
    }

    /// After the view paints at its destination, slide its leading columns
    /// into view. Headers, tabs, status and footer stay outside this rect.
    pub(crate) fn reveal(&mut self, area: Rect, buf: &mut Buffer) -> Rect {
        self.full = area;
        let visible = self.visible(area);
        if area != visible {
            let picture = PaneSnapshot::take(
                Rect {
                    width: visible.width,
                    ..area
                },
                buf,
            );
            Clear.render(area, buf);
            if self.open {
                if let Some(behind) = &self.still {
                    behind.paint(area, buf);
                }
            }
            picture.paint(visible, buf);
        }
        visible
    }

    pub(crate) fn retire(&self, body: Rect, buf: &mut Buffer) -> Rect {
        if !self.closing() {
            return Rect::default();
        }
        let target = self
            .visible(Rect {
                x: body.right() - self.full.width.min(body.width),
                width: self.full.width.min(body.width),
                ..body
            })
            .intersection(body);
        if let Some(still) = &self.still {
            Clear.render(target, buf);
            still.paint(target, buf);
        }
        target
    }

    /// Translate only the controls belonging to the moving layer.
    pub(crate) fn translate<T>(&self, hits: &mut Vec<(Rect, T)>) {
        let visible = self.visible(self.full);
        let shift = visible.x - self.full.x;
        hits.retain_mut(|(rect, _)| {
            if !self.full.intersects(*rect) {
                return true;
            }
            rect.x = rect.x.saturating_add(shift);
            *rect = rect.intersection(visible);
            !rect.is_empty()
        });
    }
}
