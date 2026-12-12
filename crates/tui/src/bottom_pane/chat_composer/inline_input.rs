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
    widgets::{StatefulWidget, Widget},
};

pub(crate) struct InlineInput(Box<ChatComposer>);

impl InlineInput {
    pub(crate) fn new(tx: AppEventSender, vim: bool) -> Self {
        let mut composer = Box::new(ChatComposer::new(true, tx, false, String::new()));
        composer.prefix = Prefix::Inline;
        composer.set_vim_enabled(vim);
        Self(composer)
    }

    pub(crate) fn set_vim_enabled(&mut self, enabled: bool) {
        self.0.set_vim_enabled(enabled);
    }
    pub(crate) fn vim_contexts(&self) -> &'static [keymap::Context] {
        self.0.vim_contexts()
    }
    pub(crate) fn vim_key(&mut self, key: KeyEvent, now: std::time::Instant) -> bool {
        self.0.vim_key(key, now)
    }
    pub(crate) fn insert_cursor(&self) -> bool {
        self.0.insert_cursor()
    }
    pub(crate) fn vim_label(&self) -> Option<&'static str> {
        self.0.vim.label()
    }
    pub(crate) fn query_open(&self) -> bool {
        self.0.vim.search.input.is_some()
    }
    pub(crate) fn editing(&self) -> bool {
        self.0.vim_owns(
            &KeyEvent::from(ratatui::crossterm::event::KeyCode::Esc),
            std::time::Instant::now(),
        )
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
        self.0
            .textarea
            .desired_height(width)
            .saturating_add(u16::from(self.query_open()))
    }
    fn cursor_pos(&self, area: Rect) -> Option<(u16, u16)> {
        if let Some((_, x)) = self.0.vim_query_line(area.width) {
            return (!area.is_empty()).then(|| (area.x + x.min(area.width - 1), area.bottom() - 1));
        }
        self.0
            .textarea
            .cursor_pos_with_state(area, *self.0.textarea_state.borrow())
    }
    fn render(&self, mut area: Rect, buf: &mut Buffer) {
        if area.is_empty() {
            return;
        }
        if let Some((line, _)) = self.0.vim_query_line(area.width) {
            line.render(Rect::new(area.x, area.bottom() - 1, area.width, 1), buf);
            area.height -= 1;
        }
        self.0.textarea_area.set(area);
        StatefulWidget::render(
            &self.0.textarea,
            area,
            buf,
            &mut self.0.textarea_state.borrow_mut(),
        );
    }
}
