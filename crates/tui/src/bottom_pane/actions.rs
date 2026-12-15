use std::cell::RefCell;

use crate::footer_hint::Footer;
use ratatui::{
    buffer::Buffer,
    crossterm::event::{KeyCode, MouseEvent},
    layout::Rect,
};

#[derive(Clone, Debug, Default)]
pub(crate) struct ActionButtons {
    hits: RefCell<Vec<(Rect, KeyCode)>>,
    press: crate::interaction::Press<KeyCode>,
}

impl ActionButtons {
    pub(crate) fn clear(&self) {
        self.hits.borrow_mut().clear();
    }

    /// Draw the fitted controls at the bottom and give the remaining rows to the body.
    pub(crate) fn render(
        &self,
        area: Rect,
        buffer: &mut Buffer,
        indent: u16,
        buttons: Footer<KeyCode>,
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
    pub(crate) fn key(&mut self, mouse: MouseEvent) -> Option<KeyCode> {
        self.press.click(mouse, self.hits.get_mut())
    }
}
