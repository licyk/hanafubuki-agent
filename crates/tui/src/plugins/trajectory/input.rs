use super::*;
use ratatui::crossterm::event::{
    KeyCode, KeyEvent, KeyEventKind, MouseButton, MouseEvent, MouseEventKind,
};

impl View {
    pub(crate) fn key_event(&mut self, key: KeyEvent) {
        if key.kind == KeyEventKind::Release {
            return;
        }
        let height = usize::from(self.layout.list.height.max(1));
        if let Some(detail) = self.detail.as_mut() {
            let step = usize::from(self.layout.detail.height.saturating_sub(1).max(1));
            match key.code {
                KeyCode::Esc | KeyCode::Char('q') => self.detail = None,
                KeyCode::Down => detail.scroll = detail.scroll.saturating_add(1),
                KeyCode::Up => detail.scroll = detail.scroll.saturating_sub(1),
                KeyCode::PageDown => detail.scroll = detail.scroll.saturating_add(step),
                KeyCode::PageUp => detail.scroll = detail.scroll.saturating_sub(step),
                KeyCode::Home => detail.scroll = 0,
                KeyCode::End => detail.scroll = detail.lines.len(),
                KeyCode::Enter if detail.next.is_some() && detail.pending.is_none() => {
                    let (section, offset) = (detail.section, detail.next.unwrap_or_default());
                    self.inspect(section, offset);
                }
                KeyCode::Char('r') => {
                    let section = detail.section;
                    self.inspect(section, 0);
                }
                KeyCode::Tab | KeyCode::BackTab => {
                    let sections = [
                        DetailSection::Overview,
                        DetailSection::Input,
                        DetailSection::Output,
                        DetailSection::Changes,
                    ];
                    let index = sections
                        .iter()
                        .position(|s| *s == detail.section)
                        .unwrap_or_default();
                    let step = if key.code == KeyCode::Tab {
                        1
                    } else {
                        sections.len() - 1
                    };
                    self.inspect(sections[(index + step) % sections.len()], 0);
                }
                _ => {}
            }
            return;
        }
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => self.done = true,
            KeyCode::Up => self.select(self.selected.saturating_sub(1)),
            KeyCode::Down => self.select(self.selected.saturating_add(1)),
            KeyCode::PageUp => self.select(self.selected.saturating_sub(height)),
            KeyCode::PageDown => self.select(self.selected.saturating_add(height)),
            KeyCode::Home => self.select(0),
            KeyCode::End => {
                self.follow = true;
                self.selected = self.visible.len().saturating_sub(1);
                self.reveal();
                self.tail();
            }
            KeyCode::Char('r') => self.tail(),
            KeyCode::Enter => self.inspect(DetailSection::Overview, 0),
            _ => {}
        }
    }

    fn select(&mut self, index: usize) {
        self.follow = false;
        self.selected = index;
        self.reveal();
        if self.top == 0 {
            self.earlier();
        }
    }

    pub(crate) fn mouse(&mut self, mouse: MouseEvent) {
        use ratatui::layout::Position;
        let point = Position::new(mouse.column, mouse.row);
        if let Some(detail) = self.detail.as_mut() {
            if self.layout.detail.contains(point) {
                match mouse.kind {
                    MouseEventKind::ScrollDown => detail.scroll = detail.scroll.saturating_add(3),
                    MouseEventKind::ScrollUp => detail.scroll = detail.scroll.saturating_sub(3),
                    _ => {}
                }
                return;
            }
        }
        if self.layout.list.contains(point) {
            match mouse.kind {
                MouseEventKind::Down(MouseButton::Left) => {
                    let index = self.top + usize::from(mouse.row - self.layout.list.y);
                    if index < self.visible.len() {
                        self.select(index);
                        self.inspect(DetailSection::Overview, 0);
                    }
                }
                MouseEventKind::ScrollUp => {
                    self.detail = None;
                    self.select(self.selected.saturating_sub(3));
                }
                MouseEventKind::ScrollDown => {
                    self.detail = None;
                    self.select(self.selected.saturating_add(3));
                }
                _ => {}
            }
        }
    }
}
