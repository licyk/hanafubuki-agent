use super::{input::Action, render::take_line, summary, DetailSection, Rect, Tab, View};
use crate::{
    motion::Slide,
    split_pane::{paint_divider, Edge},
};
use ratatui::{
    buffer::Buffer,
    widgets::{Paragraph, Widget},
};
use std::time::Instant;

impl View {
    pub(crate) fn prepare_frame(&mut self, area: Rect, now: Instant, previous: &Buffer) -> bool {
        let last = self.last_frame.replace((area, self.tab));
        let animate = last == Some((area, self.tab)) && self.help.is_none();
        if last.is_some_and(|(rect, _)| rect != area) {
            self.cancel_pointer();
        }
        let behind = if self.layout.body.width < 92 {
            self.layout.body
        } else if self.tab != Tab::Trajectory {
            self.layout.detail
        } else {
            Rect::default()
        };
        self.slide.advance(
            self.detail.is_some(),
            now,
            animate.then_some(previous),
            behind,
        );
        self.slide.moving()
    }

    pub(crate) fn can_resize(&self) -> bool {
        !self.captures_keys()
            && self.divider.visible()
            && (self.tab != Tab::Trajectory || self.detail.is_some())
    }

    pub(crate) fn hover_targets(&self, targets: &mut Vec<Rect>) {
        targets.extend(self.layout.targets.iter().map(|(rect, _)| *rect));
        targets.extend(self.divider.region());
    }

    pub(crate) fn suspend(&mut self) {
        self.last_frame = None;
        self.slide = Slide::default();
        self.placement = None;
        self.divider.bind(None);
        self.cancel_pointer();
        self.layout = super::Layout::default();
    }

    fn overview_title(&mut self, mut rect: Rect, width: usize) {
        rect.width = width.min(usize::from(rect.width)) as u16;
        rect.height = 1;
        self.layout
            .targets
            .push((rect, Action::Detail(DetailSection::Overview)));
    }

    pub(super) fn draw_panes(&mut self, body: Rect, buf: &mut Buffer) {
        self.layout.body = body;
        let inspecting = self.detail.is_some();
        let summary = self.tab != Tab::Trajectory;
        let wide = body.width >= 92;
        let mut list = body;
        let mut destination = body;
        let mut track = Rect::default();
        let mut active = None;
        if wide && (summary || inspecting || self.slide.closing()) {
            // Keep room for the four text tabs and a useful row label with its status.
            let full = self.divider.split(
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
                full.slide(self.slide.fraction())
            };
            if !self.slide.moving() && !self.captures_keys() {
                active = Some(full);
            }
            destination = full.right;
            track = split.divider;
            list = split.left;
        } else if inspecting {
            list = Rect::default();
        } else if list.height > 4 {
            if let Some(entry) = self.selected_entry() {
                let line = take_line(&mut list);
                let title = summary::short(&entry.row);
                self.overview_title(line, title.width());
                title.render(line, buf);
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
                if !self.slide.moving() {
                    self.placement = image;
                }
            }
            self.layout.detail = self.slide.reveal(destination, buf);
            self.slide.translate(&mut self.layout.targets);
        } else if summary && wide {
            self.layout.detail = destination;
            if let Some(entry) = self.selected_entry() {
                let lines = summary::overview(&entry.row, destination.width);
                if let Some(title) = lines.first() {
                    self.overview_title(destination, title.width());
                }
                Paragraph::new(lines).render(destination, buf);
            }
        }
        self.layout.list = list;
        if !list.is_empty() {
            self.reveal();
            self.draw_rows(list, buf);
        }
        self.divider.bind(active);
        paint_divider(track, buf, self.divider.dragging());
        if self.slide.closing() {
            let covered = self.slide.retire(body, buf);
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
