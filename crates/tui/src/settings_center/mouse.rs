// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

use super::{KeyCode, KeyEvent, KeyModifiers, Page, SettingsCenter};
use ratatui::{
    crossterm::event::{MouseButton, MouseEvent, MouseEventKind},
    layout::{Position, Rect},
};

const WHEEL_ROWS: usize = 3;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Target {
    Ancestor(usize),
    Tab(usize),
    Row(usize),
    Key(crate::key_hint::KeyBinding),
}

pub(crate) enum MouseRoute {
    Center,
    Hosted,
    HostedKey(KeyEvent),
}

impl SettingsCenter {
    pub(crate) fn cancel_press(&mut self) {
        self.press.cancel();
    }

    pub(crate) fn hosted_controls(
        &mut self,
        buttons: Vec<(Rect, crate::key_hint::KeyBinding)>,
        modal: bool,
    ) {
        if modal {
            self.layout.breadcrumbs.clear();
        }
        self.layout.footer = buttons;
    }

    fn targets(&self) -> impl Iterator<Item = (Rect, Target)> + '_ {
        let layout = &self.layout;
        let ancestors = self.pages.len().saturating_sub(1);
        let editing = self.editing();
        layout
            .breadcrumbs
            .iter()
            .filter(move |(_, index)| *index < ancestors)
            .map(|(rect, index)| (*rect, Target::Ancestor(*index)))
            .chain(layout.tabs.iter().map(|(rect, i)| (*rect, Target::Tab(*i))))
            .chain(layout.rows.iter().map(|(y, i)| {
                (
                    Rect {
                        y: *y,
                        height: 1,
                        ..layout.list
                    },
                    Target::Row(*i),
                )
            }))
            .filter(move |(rect, _)| !editing && !rect.is_empty())
            .chain(
                layout
                    .footer
                    .iter()
                    .map(|(rect, key)| (*rect, Target::Key(*key))),
            )
    }

    pub(crate) fn hover_targets(&self, out: &mut Vec<Rect>) {
        out.extend(self.targets().map(|(area, _)| area));
    }

    /// A hosted command owns its own body. Only the ancestors above it
    /// belong to Settings. A new catalog or a key cancels any held row.
    pub(crate) fn handle_mouse(&mut self, mouse: MouseEvent) -> MouseRoute {
        let at = Position::new(mouse.column, mouse.row);
        let hit = match mouse.kind {
            MouseEventKind::Down(MouseButton::Left) | MouseEventKind::Up(MouseButton::Left) => self
                .targets()
                .find_map(|(area, target)| area.contains(at).then_some(target)),
            _ => None,
        };
        let held = self.press.origin().is_some();
        let action = self.press.update(mouse, hit);
        if let Some(Target::Ancestor(index)) = action {
            self.return_to(index);
            return MouseRoute::Center;
        }
        if self.hosted_command().is_some() {
            return match action {
                Some(Target::Key(key)) => MouseRoute::HostedKey(key.event()),
                _ if held || self.press.origin().is_some() => MouseRoute::Center,
                _ => MouseRoute::Hosted,
            };
        }
        if !self.editing() && self.layout.list.contains(at) {
            let key = match mouse.kind {
                MouseEventKind::ScrollUp => Some(KeyCode::Up),
                MouseEventKind::ScrollDown => Some(KeyCode::Down),
                _ => None,
            };
            if let Some(code) = key {
                for _ in 0..WHEEL_ROWS {
                    self.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
                }
                return MouseRoute::Center;
            }
        }
        match action {
            Some(Target::Key(key)) => self.handle_key(key.event()),
            Some(Target::Tab(index)) => {
                if let (Some(Page::Main(page)), Some(catalog)) =
                    (self.pages.last_mut(), self.catalog.as_ref())
                {
                    page.show_tab(catalog, index);
                }
            }
            Some(Target::Row(index)) => {
                if let Some(list) = self.pages.last_mut().and_then(Page::list_mut) {
                    if list.selected == index {
                        self.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
                    } else {
                        list.selected = index;
                    }
                }
            }
            _ => {}
        }
        MouseRoute::Center
    }
}
