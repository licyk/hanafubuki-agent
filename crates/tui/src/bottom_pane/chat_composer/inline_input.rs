// Modified from OpenAI Codex e03a040551 (Apache-2.0).

//! Restricted editor for an optional answer. The question owns navigation
//! and submission. Editing shares the prompt's undo, paste and mouse logic.

use super::{ChatComposer, Prefix};
use crate::app_event::AppEventSender;
use crate::clipboard::reading::Trigger;
use crate::keymap::{self, Action};
use crate::render::renderable::Renderable;
use ratatui::{
    buffer::Buffer,
    crossterm::event::{KeyEvent, MouseEvent},
    layout::{Position, Rect},
    widgets::StatefulWidget,
};

pub(crate) struct InlineInput(Box<ChatComposer>);

impl InlineInput {
    pub(crate) fn new(tx: AppEventSender) -> Self {
        let mut composer = Box::new(ChatComposer::new(true, tx, false, String::new()));
        composer.prefix = Prefix::Inline;
        Self(composer)
    }

    pub(crate) fn text(&self) -> &str {
        self.0.textarea.text()
    }
    pub(crate) fn input(&mut self, key: KeyEvent) {
        if keymap::matches(Action::PasteImage, &key) {
            self.0.paste_clipboard(Trigger::Key);
        } else if !self.0.handle_edit_history_key(key) {
            self.0.edit_key(key, std::time::Instant::now());
        }
    }
    pub(crate) fn paste(&mut self, text: String) {
        self.0.handle_paste(text);
    }
    pub(crate) fn paste_pending(&self) -> bool {
        self.0.paste_pending()
    }
    pub(crate) fn finish_paste(&mut self) {
        self.0.finish_paste();
    }
    pub(crate) fn cancel_edit(&mut self) -> bool {
        self.0.clear_selection() || self.0.cancel_paste()
    }
    pub(crate) fn selected_text(&self, point: Option<Position>) -> Option<&str> {
        self.0.selected_text(point)
    }
    pub(crate) fn mouse(&mut self, event: MouseEvent) -> bool {
        self.0.handle_textarea_mouse(event)
    }
}

impl Renderable for InlineInput {
    fn desired_height(&self, width: u16) -> u16 {
        self.0.textarea.desired_height(width)
    }
    fn cursor_pos(&self, area: Rect) -> Option<(u16, u16)> {
        self.0
            .textarea
            .cursor_pos_with_state(area, *self.0.textarea_state.borrow())
    }
    fn render(&self, area: Rect, buf: &mut Buffer) {
        self.0.textarea_area.set(area);
        StatefulWidget::render(
            &self.0.textarea,
            area,
            buf,
            &mut self.0.textarea_state.borrow_mut(),
        );
    }
}
