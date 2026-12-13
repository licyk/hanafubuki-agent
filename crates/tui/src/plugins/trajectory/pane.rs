use super::{input::Action, render::take_line, summary, DetailSection, Rect, Tab, View};
use crate::{
    motion::Slide,
    split_pane::{paint_divider, Divider, Edge},
};
use ratatui::{
    buffer::Buffer,
    widgets::{Paragraph, Widget},
};
use std::time::Instant;

#[derive(Default)]
pub(super) struct Pane {
    last: Option<(Rect, Tab)>,
    slide: Slide,
    divider: Divider,
}

impl View {
    pub(crate) fn prepare_frame(&mut self, area: Rect, now: Instant, previous: &Buffer) -> bool {
        let last = self.pane.last.replace((area, self.tab));
        let animate = last == Some((area, self.tab)) && self.help.is_none();
        let behind = if self.layout.body.width < 92 {
            self.layout.body
        } else if self.tab != Tab::Trajectory {
            self.layout.detail
        } else {
            Rect::default()
        };
        self.pane.slide.advance(
            self.detail.is_some(),
            now,
            animate.then_some(previous),
            behind,
        );
        self.pane.slide.moving()
    }

    pub(crate) fn suspend(&mut self) {
        self.pane.last = None;
        self.pane.slide = Slide::default();
        self.placement = None;
        self.pointer = None;
        self.layout = super::Layout::default();
    }

    pub(super) fn draw_panes(&mut self, body: Rect, buf: &mut Buffer) {
        self.layout.body = body;
        let inspecting = self.detail.is_some();
        let summary = self.tab != Tab::Trajectory;
        let wide = body.width >= 92;
        let mut list = body;
        let mut destination = body;
        let mut track = Rect::default();
        if wide && (summary || inspecting || self.pane.slide.closing()) {
            // Keep room for the four text tabs and a useful row label with its status.
            let full = self.pane.divider.split(
                body,
                Edge::Right,
                body.width - body.width / 5 * 2 - 2,
                40,
                32,
                2,
            );
            let split = if summary {
                full
            } else {
                full.slide(self.pane.slide.fraction())
            };
            destination = full.right;
            track = split.divider;
            list = split.left;
        } else if inspecting {
            list = Rect::default();
        } else if list.height > 4 {
            if let Some(entry) = self.selected_entry() {
                let line = take_line(&mut list);
                summary::short(&entry.row).render(line, buf);
                self.target(line, Action::Detail(DetailSection::Overview), buf);
            }
        }

        if inspecting {
            let mut content = destination;
            self.detail_tabs(take_line(&mut content), buf);
            if let (Some(inspector), Some(raw)) =
                (&mut self.detail, self.visible.get(self.selected))
            {
                let image = inspector.render(content, buf, &self.entries[*raw].row);
                // Native graphic protocols cannot clip to the moving cell boundary.
                if !self.pane.slide.moving() {
                    self.placement = image;
                }
            }
            self.layout.detail = self.pane.slide.reveal(destination, buf);
            self.pane.slide.translate(&mut self.layout.targets);
        } else if summary && wide {
            self.layout.detail = destination;
            if let Some(entry) = self.selected_entry() {
                let lines = summary::overview(&entry.row, destination.width);
                Paragraph::new(lines).render(destination, buf);
                self.target(destination, Action::Detail(DetailSection::Overview), buf);
            }
        }
        self.layout.list = list;
        if !list.is_empty() {
            self.reveal();
            self.draw_rows(list, buf);
        }
        paint_divider(track, buf, self.pane.divider.dragging());
        if self.pane.slide.closing() {
            let covered = self.pane.slide.retire(body, buf);
            // The departing picture has no live controls. Only exposed columns
            // in the underlying page can take a click or scroll.
            let uncover = |rect: &mut Rect| {
                if rect.intersects(covered) {
                    rect.width = covered.left().saturating_sub(rect.left());
                }
            };
            uncover(&mut self.layout.list);
            for (rect, _) in &mut self.layout.targets {
                uncover(rect);
            }
        }
    }
}
