// Modified from OpenAI Codex rust-v0.93.0 (Apache-2.0).

use super::{AgentSessionId, KeyCode, Rect, ResumePicker, SessionFilter};
use crate::{
    footer_hint::{Footer, Hint},
    interaction::Press,
};
use ratatui::crossterm::event::{KeyEvent, MouseEvent, MouseEventKind};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Target {
    Session(usize, AgentSessionId),
    Archive(AgentSessionId),
    Quit,
    Filter(SessionFilter),
    Key(KeyCode),
}

#[derive(Default)]
pub(super) struct Controls {
    press: Press<Target>,
    hits: Vec<(Rect, Target)>,
}

impl Controls {
    pub(super) fn cancel(&mut self) {
        self.press.cancel();
    }
}

impl ResumePicker {
    pub(super) fn footer(&self, area: Rect) -> Footer<Target> {
        let esc = if self.at_startup { "start new" } else { "back" };
        let (enter, tab, archive) = if self.archived {
            ("restore", "others", "restore")
        } else {
            ("resume", "archived", "archive")
        };
        let selected = self
            .rows
            .get(self.selected)
            .filter(|_| !self.writing())
            .map(|row| Target::Session(self.selected, row.session_id));
        let hints = vec![
            Hint::key("enter", enter, selected, 8),
            Hint::key("esc", esc, Some(Target::Key(KeyCode::Esc)), 9),
            Hint::key("tab", tab, Some(Target::Key(KeyCode::Tab)), 5),
            Hint::key(
                "←/→",
                "filter",
                Some(Target::Filter(self.filter.toggled())),
                4,
            ),
            Hint::key(
                "ctrl + a",
                archive,
                self.rows
                    .get(self.selected)
                    .filter(|_| !self.writing())
                    .map(|row| Target::Archive(row.session_id)),
                3,
            ),
            Hint::key("ctrl + c", "quit", Some(Target::Quit), 2),
        ];
        // Keep the current row and make room for search when space permits.
        let height = area
            .height
            .saturating_sub(2)
            .max(u16::from(area.height > 1));
        Footer::fit(hints, area.width, height)
    }

    pub(super) fn bind_controls(&mut self, mut hits: Vec<(Rect, Target)>) {
        hits.extend(
            self.filter_tabs
                .iter()
                .filter(|tab| tab.filter != self.filter)
                .map(|tab| (tab.area, Target::Filter(tab.filter))),
        );
        if !self.writing() {
            hits.extend(
                self.list_area
                    .rows()
                    .zip(self.rows.iter().enumerate().skip(self.scroll_top))
                    .map(|(rect, (index, row))| (rect, Target::Session(index, row.session_id))),
            );
        }
        self.controls.hits = hits;
    }

    pub(crate) fn hover_targets(&self, targets: &mut Vec<Rect>) {
        targets.extend(self.controls.hits.iter().map(|(area, _)| *area));
    }

    pub(crate) fn pointer_event(&mut self, mouse: MouseEvent) -> Option<KeyEvent> {
        let target = self.controls.press.click(mouse, &self.controls.hits);
        if self.list_area.contains((mouse.column, mouse.row).into()) {
            match mouse.kind {
                MouseEventKind::ScrollUp => return Some(KeyCode::Up.into()),
                MouseEventKind::ScrollDown => return Some(KeyCode::Down.into()),
                _ => {}
            }
        }
        match target? {
            Target::Filter(filter) => (filter != self.filter).then_some(match filter {
                SessionFilter::Cwd => KeyCode::Left,
                SessionFilter::All => KeyCode::Right,
            }),
            Target::Session(index, id) => {
                if self.writing() || self.rows.get(index)?.session_id != id {
                    return None;
                }
                self.selected = index;
                Some(KeyCode::Enter)
            }
            Target::Key(key) => Some(key),
            Target::Archive(id) => {
                return (!self.writing() && self.rows.get(self.selected)?.session_id == id)
                    .then(|| crate::key_hint::ctrl(KeyCode::Char('a')).event());
            }
            Target::Quit => return Some(crate::key_hint::ctrl(KeyCode::Char('c')).event()),
        }
        .map(KeyEvent::from)
    }
}
