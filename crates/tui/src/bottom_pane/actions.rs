use std::cell::RefCell;

use ratatui::{
    buffer::Buffer,
    crossterm::event::{KeyCode, MouseEvent},
    layout::Rect,
    style::Stylize,
    text::Line,
    widgets::Widget,
};

#[derive(Default)]
pub(crate) struct ActionButtons {
    hits: RefCell<Vec<(Rect, KeyCode)>>,
    press: crate::interaction::Press<KeyCode>,
}

impl ActionButtons {
    pub(crate) fn render(&self, area: Rect, buffer: &mut Buffer, buttons: &[(&str, KeyCode)]) {
        let mut hits = self.hits.borrow_mut();
        hits.clear();
        let mut x = area.x;
        for &(label, key) in buttons {
            let line = Line::from(label.dim());
            let rect = Rect::new(x, area.y, line.width() as u16, 1).intersection(area);
            line.render(rect, buffer);
            if !rect.is_empty() {
                hits.push((rect, key));
            }
            x = rect.right().saturating_add(2);
        }
    }

    pub(crate) fn clear(&self) {
        self.hits.borrow_mut().clear();
    }

    pub(crate) fn hover_targets(&self, out: &mut Vec<Rect>) {
        out.extend(self.hits.borrow().iter().map(|(rect, _)| *rect));
    }
    pub(crate) fn key(&mut self, mouse: MouseEvent) -> Option<KeyCode> {
        self.press.click(mouse, self.hits.get_mut())
    }
}
