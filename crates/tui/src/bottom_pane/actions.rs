use std::cell::RefCell;

use crate::footer_hint::Footer;
use ratatui::{
    buffer::Buffer,
    crossterm::event::{KeyCode, MouseEvent},
    layout::Rect,
};

#[derive(Clone, Debug)]
pub(crate) struct ActionButtons<A = KeyCode> {
    hits: RefCell<Vec<(Rect, A)>>,
    press: crate::interaction::Press<A>,
}

impl<A> Default for ActionButtons<A> {
    fn default() -> Self {
        Self {
            hits: Default::default(),
            press: Default::default(),
        }
    }
}

impl<A: Clone + PartialEq> ActionButtons<A> {
    pub(crate) fn clear(&self) {
        self.hits.borrow_mut().clear();
    }

    /// Draw the fitted controls at the bottom and give the remaining rows to the body.
    pub(crate) fn render(
        &self,
        area: Rect,
        buffer: &mut Buffer,
        indent: u16,
        buttons: Footer<A>,
    ) -> Rect {
        let indent = indent.min(area.width);
        let height = buttons.height().min(area.height);
        let footer = Rect::new(
            area.x + indent,
            area.bottom() - height,
            area.width - indent,
            height,
        );
        *self.hits.borrow_mut() = buttons.paint(footer, buffer);
        Rect {
            height: area.height - height,
            ..area
        }
    }

    pub(crate) fn cancel(&mut self) {
        self.press.cancel();
    }

    pub(crate) fn hover_targets(&self, out: &mut Vec<Rect>) {
        out.extend(self.hits.borrow().iter().map(|(rect, _)| *rect));
    }
    pub(crate) fn key(&mut self, mouse: MouseEvent) -> Option<A> {
        self.press.click(mouse, self.hits.get_mut())
    }
}
