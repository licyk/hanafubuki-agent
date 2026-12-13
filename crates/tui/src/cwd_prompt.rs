// Modified from OpenAI Codex rust-v0.93.0 (Apache-2.0).

//! Which directory a resumed session works in, when the two differ: the
//! one the interface was launched in, or the one the session recorded
//! (Codex's `cwd_prompt`). Shown only while `tui.resumeCwd` is unset.

use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::crossterm::event::{MouseEvent, MouseEventKind};
use ratatui::layout::Rect;
use ratatui::widgets::{Clear, Widget};

/// What the person chose.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CwdChoice {
    /// Stay where the interface was launched.
    Current,
    /// Move to where the session worked.
    Session,
}

/// The previous working directory is selected initially. Esc stays here.
#[derive(Debug)]
pub(crate) struct CwdPrompt {
    /// `false` while the session's directory is highlighted.
    current_highlighted: bool,
    hits: std::cell::Cell<[(Rect, CwdChoice); 2]>,
    press: crate::interaction::Press<CwdChoice>,
    current_cwd: String,
    session_cwd: String,
}

impl CwdPrompt {
    pub(crate) fn new(current_cwd: String, session_cwd: String) -> Self {
        Self {
            current_highlighted: false,
            hits: std::cell::Cell::new([
                (Rect::default(), CwdChoice::Current),
                (Rect::default(), CwdChoice::Session),
            ]),
            press: Default::default(),
            current_cwd,
            session_cwd,
        }
    }

    /// The choice, once made; `None` while the prompt waits, or when it was
    /// dismissed with Esc (`Some(None)` there, so the caller can tell).
    pub(crate) fn handle_key(&mut self, key: KeyEvent) -> Option<Option<CwdChoice>> {
        if key.kind == KeyEventKind::Release {
            return None;
        }
        self.press.cancel();
        match key.code {
            KeyCode::Esc => Some(None),
            KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => Some(None),
            KeyCode::Up | KeyCode::Down | KeyCode::Left | KeyCode::Right | KeyCode::Tab => {
                self.current_highlighted = !self.current_highlighted;
                None
            }
            KeyCode::Char('1') => Some(Some(CwdChoice::Current)),
            KeyCode::Char('2') => Some(Some(CwdChoice::Session)),
            KeyCode::Enter if key.modifiers.is_empty() => Some(Some(if self.current_highlighted {
                CwdChoice::Current
            } else {
                CwdChoice::Session
            })),
            _ => None,
        }
    }

    pub(crate) fn mouse_key(&mut self, mouse: MouseEvent) -> Option<KeyEvent> {
        let hits = self.hits.get();
        let choice = self.press.click(mouse, &hits);
        let code = match mouse.kind {
            MouseEventKind::ScrollDown | MouseEventKind::ScrollUp => {
                crate::interaction::target_at(&hits, (mouse.column, mouse.row).into())?;
                KeyCode::Tab
            }
            _ => match choice? {
                CwdChoice::Current => KeyCode::Char('1'),
                CwdChoice::Session => KeyCode::Char('2'),
            },
        };
        Some(KeyEvent::from(code))
    }

    pub(crate) fn render(&self, area: Rect, buf: &mut Buffer, hover: &mut Vec<Rect>) {
        Clear.render(area, buf);
        let choices = crate::confirmation::paint_choice(
            area,
            buf,
            "Resume in which directory?",
            "",
            [
                &format!("1. Launch · {}", self.current_cwd),
                &format!("2. Session · {}", self.session_cwd),
            ],
            !self.current_highlighted,
            "keep launch directory",
        );
        self.hits.set([
            (choices[0], CwdChoice::Current),
            (choices[1], CwdChoice::Session),
        ]);
        hover.extend(choices.into_iter().filter(|rect| !rect.is_empty()));
    }
}

#[cfg(test)]
mod tests;
