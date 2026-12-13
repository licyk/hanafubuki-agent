use super::{render, Tasks};
use crate::motion::Slide;
use ratatui::{buffer::Buffer, layout::Rect};
use std::time::Instant;

#[derive(Default)]
pub(super) struct Transitions {
    last: Option<Rect>,
    pub(super) list: Slide,
    pub(super) details: Slide,
    pub(super) output: Slide,
    pub(super) leaving: bool,
}

impl Transitions {
    pub(super) fn moving(&self) -> bool {
        self.list.moving() || self.details.moving() || self.output.moving()
    }
}

impl Tasks {
    pub(crate) fn prepare_frame(&mut self, area: Rect, now: Instant, previous: Option<&Buffer>) {
        let split = render::fits(render::inner(area).width);
        let show_details = (split || self.in_details) && self.len() > 0;
        let nav = &mut self.motion;
        let resized = nav.last.replace(area).is_some_and(|last| last != area);
        let previous =
            previous.filter(|_| !resized && self.help.is_none() && self.confirmation.is_none());
        let viewing_output = self.output.is_some();
        let body = self.screen.body;
        nav.output.advance(viewing_output, now, previous, body);
        let base = previous.filter(|_| !viewing_output && !nav.output.moving());
        nav.details.advance(
            show_details && !nav.leaving,
            now,
            base,
            if split { Rect::default() } else { body },
        );
        nav.list.advance(
            !split && !nav.leaving,
            now,
            base.filter(|_| !show_details && !nav.details.moving()),
            Rect::default(),
        );
        if nav.moving() {
            self.divider.bind(None);
        }
    }

    pub(crate) fn start_leaving(&mut self) -> bool {
        if self.motion.list.fraction() == 0.0 && self.motion.details.fraction() == 0.0 {
            return false;
        }
        self.motion.leaving = true;
        self.divider.bind(None);
        self.press.cancel();
        self.screen.hits.clear();
        true
    }

    pub(crate) fn leaving(&self) -> bool {
        self.motion.leaving
    }

    pub(crate) fn finished(&self) -> bool {
        self.leaving() && !self.motion.moving()
    }

    pub(super) fn single_detail(&self) -> bool {
        self.in_details && !self.screen.split
    }
}
