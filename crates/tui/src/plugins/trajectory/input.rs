use super::*;
use crate::clipboard::Clipboard;
use crate::keymap::{self, Action as Binding};
use crate::split_pane::Resize;
use ratatui::crossterm::event::{
    KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::layout::Position;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Action {
    Row(usize, TrajectoryKey),
    Tab(Tab),
    Detail(DetailSection),
    Key(KeyCode),
}

impl View {
    pub(crate) fn captures_keys(&self) -> bool {
        self.help.is_some() || self.editing.is_some()
    }

    pub(crate) fn key_event(&mut self, key: KeyEvent, clipboard: &mut Clipboard) {
        if key.kind == KeyEventKind::Release {
            return;
        }
        self.cancel_pointer();
        if self.can_resize() {
            if let Some(change) = Resize::of(&key) {
                self.divider.adjust(change);
                return;
            }
        }
        if self.help.is_none() {
            if let Some(text) = self.editing.as_mut() {
                match key.code {
                    KeyCode::Esc => self.editing = None,
                    KeyCode::Enter if !text.trim().is_empty() => {
                        let query = text.trim().to_owned();
                        self.start_search(query);
                    }
                    KeyCode::Enter => self.editing = None,
                    KeyCode::Backspace => {
                        text.pop();
                    }
                    KeyCode::Char(c) if !crate::key_hint::has_ctrl_or_alt(key.modifiers) => {
                        text.push(c)
                    }
                    _ => {}
                }
                self.layout.targets.clear();
                return;
            }
        }
        let code = if key.code == KeyCode::Esc {
            KeyCode::Esc
        } else if let Some(code) = pager_key(&key) {
            code
        } else if matches!(
            key.code,
            KeyCode::Home
                | KeyCode::End
                | KeyCode::Up
                | KeyCode::Down
                | KeyCode::PageUp
                | KeyCode::PageDown
        ) || key
            .modifiers
            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
        {
            return;
        } else {
            key.code
        };
        self.dispatch(code, clipboard);
        self.layout.targets.clear();
    }

    fn dispatch(&mut self, code: KeyCode, clipboard: &mut Clipboard) {
        self.notice = None;
        self.jump = None;
        let height = usize::from(self.layout.list.height.max(1));
        if let Some(offset) = self.help.as_mut() {
            match code {
                KeyCode::Esc | KeyCode::Char('?') => self.help = None,
                KeyCode::Up => *offset = offset.saturating_sub(1),
                KeyCode::Down => *offset = offset.saturating_add(1),
                KeyCode::PageUp => *offset = offset.saturating_sub(height),
                KeyCode::PageDown => *offset = offset.saturating_add(height),
                KeyCode::Home => *offset = 0,
                KeyCode::End => *offset = usize::MAX,
                _ => {}
            }
            return;
        }
        if code == KeyCode::Char('?') {
            self.help = Some(0);
            return;
        }
        if let Some(detail) = self.detail.as_mut() {
            let step = usize::from(self.layout.detail.height.saturating_sub(1).max(1));
            match code {
                KeyCode::Esc => self.detail = None,
                KeyCode::Char('m' | '=' | '+' | '-' | 'h' | 'l' | '0') => self.chart_key(code),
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
                KeyCode::Char('c') if !detail.text.is_empty() => {
                    if let Some(&raw) = self.visible.get(self.selected) {
                        let text = detail.copy_text(&self.entries[raw].row);
                        self.notice = Some(
                            clipboard
                                .copy(&text)
                                .map(|s| s.message(text.chars().count()))
                                .unwrap_or_else(|e| e),
                        );
                    }
                }
                KeyCode::Char('r') => {
                    let section = detail.section;
                    self.inspect(section, 0);
                }
                KeyCode::Tab | KeyCode::BackTab | KeyCode::Left | KeyCode::Right => {
                    let section = detail.section;
                    let sections = self.sections();
                    if let Some((s, _)) = cycle(&sections, |item| item.0 == section, code) {
                        self.inspect(*s, 0);
                    }
                }
                _ => {}
            }
            return;
        }
        match code {
            KeyCode::Esc if self.search.is_some() => self.stop_search(),
            KeyCode::Esc if self.timeline.clear_range() => {}
            KeyCode::Esc => self.done = true,
            KeyCode::Up => self.select(self.selected.saturating_sub(1)),
            KeyCode::Down => self.select(self.selected.saturating_add(1)),
            KeyCode::PageUp => self.select(self.selected.saturating_sub(height)),
            KeyCode::PageDown => self.select(self.selected.saturating_add(height)),
            KeyCode::Home => self.select(0),
            KeyCode::End => {
                self.stop_search();
                self.chart_key(KeyCode::Char('0'));
                self.follow = true;
                self.selected = self.visible.len().saturating_sub(1);
                self.reveal();
                self.tail();
            }
            KeyCode::Tab | KeyCode::BackTab => {
                if let Some(tab) = cycle(&Tab::ALL, |t| *t == self.tab, code) {
                    self.set_tab(*tab);
                }
            }
            KeyCode::Left | KeyCode::Right => self.fold(code == KeyCode::Left),
            KeyCode::Char('[' | ']') => self.adjacent_request(code == KeyCode::Char(']')),
            KeyCode::Char('g') => self.related(),
            KeyCode::Char('/') => {
                self.follow = false;
                self.editing = Some(String::new());
            }
            KeyCode::Char('n' | 'N') => self.next_hit(code == KeyCode::Char('n')),
            KeyCode::Char('r') => {
                if let Some(search) = &self.search {
                    self.start_search(search.text.clone());
                } else {
                    self.tail();
                }
            }
            KeyCode::Enter => self.inspect(DetailSection::Overview, 0),
            KeyCode::Char('d')
                if self
                    .sections()
                    .iter()
                    .any(|(s, _)| *s == DetailSection::Changes) =>
            {
                self.inspect(DetailSection::Changes, 0)
            }
            _ => self.chart_key(code),
        }
    }

    pub(super) fn cancel_pointer(&mut self) {
        self.pointer = None;
        self.divider.cancel_drag();
        self.timeline.cancel_drag();
        self.press.cancel();
    }

    pub(crate) fn mouse(&mut self, mouse: MouseEvent, clipboard: &mut Clipboard) {
        let point = Position::new(mouse.column, mouse.row);
        let scroll = match mouse.kind {
            MouseEventKind::ScrollDown => 3,
            MouseEventKind::ScrollUp => -3,
            _ => 0,
        };
        if !self.captures_keys() && self.divider.mouse(mouse) {
            self.pointer = None;
            self.press.cancel();
            return;
        }
        self.pointer = Some(point);
        let action = self.press.click(mouse, &self.layout.targets);
        if let Some(top) = self.help.as_mut() {
            *top = top.saturating_add_signed(scroll);
            if action == Some(Action::Key(KeyCode::Esc)) {
                self.help = None;
                self.layout.targets.clear();
            }
            return;
        }
        if self.editing.is_some() {
            if let Some(Action::Key(code @ (KeyCode::Enter | KeyCode::Esc))) = action {
                self.key_event(KeyEvent::new(code, KeyModifiers::NONE), clipboard);
            }
            return;
        }
        if mouse.kind == MouseEventKind::Down(MouseButton::Left) || scroll != 0 {
            self.jump = None;
            self.notice = None;
        }
        if self.chart_mouse(point, mouse.kind) {
            return;
        }
        if let Some(action) = action {
            self.layout.targets.clear();
            match action {
                Action::Tab(tab) => self.set_tab(tab),
                Action::Detail(section) => self.inspect(section, 0),
                Action::Key(code) => self.dispatch(code, clipboard),
                Action::Row(i, key) => {
                    let Some(&raw) = self.visible.get(i) else {
                        return;
                    };
                    if self.entries[raw].row.key != key {
                        return;
                    }
                    self.select(i);
                    if self.tab == Tab::Trajectory && self.entries[raw].children {
                        self.fold(!self.folded.contains(&key));
                    } else {
                        self.inspect(DetailSection::Overview, 0);
                    }
                }
            }
        } else if scroll != 0 {
            if self.layout.detail.contains(point) {
                if let Some(detail) = self.detail.as_mut() {
                    detail.scroll = detail.scroll.saturating_add_signed(scroll);
                }
            } else if self.layout.list.contains(point) {
                self.select(self.selected.saturating_add_signed(scroll));
            }
        }
    }
}

fn cycle<T>(items: &[T], selected: impl Fn(&T) -> bool, code: KeyCode) -> Option<&T> {
    let index = items.iter().position(selected)?;
    let step = if matches!(code, KeyCode::Tab | KeyCode::Right) {
        1
    } else {
        items.len() - 1
    };
    items.get((index + step) % items.len())
}

fn pager_key(key: &KeyEvent) -> Option<KeyCode> {
    [
        (Binding::Close, KeyCode::Esc),
        (Binding::ScrollUp, KeyCode::Up),
        (Binding::ScrollDown, KeyCode::Down),
        (Binding::PageUp, KeyCode::PageUp),
        (Binding::PageDown, KeyCode::PageDown),
        (Binding::JumpTop, KeyCode::Home),
        (Binding::JumpBottom, KeyCode::End),
    ]
    .into_iter()
    .find_map(|(action, code)| keymap::matches(action, key).then_some(code))
}
