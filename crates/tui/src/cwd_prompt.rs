// Modified from OpenAI Codex rust-v0.93.0 (Apache-2.0).

//! Which directory a resumed session works in, when the two differ: the
//! one the interface was launched in, or the one the session recorded
//! (Codex's `cwd_prompt`). Shown only while `tui.resumeCwd` is unset.

use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::layout::Rect;
use ratatui::style::Stylize as _;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Clear, Paragraph, Widget};

/// What the person chose.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CwdChoice {
    /// Stay where the interface was launched.
    Current,
    /// Move to where the session worked.
    Session,
}

/// Only the arrows and Enter: the prompt holds no text, so every other key
/// is ignored rather than taken for a message.
#[derive(Debug, Default)]
pub(crate) struct CwdPrompt {
    /// `false` while the session's directory is highlighted.
    current_highlighted: bool,
    choice: Option<CwdChoice>,
    current_cwd: String,
    session_cwd: String,
}

impl CwdPrompt {
    pub(crate) fn new(current_cwd: String, session_cwd: String) -> Self {
        Self {
            current_highlighted: false,
            choice: None,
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
        match key.code {
            KeyCode::Esc => {
                self.choice = None;
                Some(None)
            }
            KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                self.choice = None;
                Some(None)
            }
            KeyCode::Up | KeyCode::Down | KeyCode::Left | KeyCode::Right | KeyCode::Tab => {
                self.current_highlighted = !self.current_highlighted;
                None
            }
            KeyCode::Char('1') => {
                self.current_highlighted = true;
                self.choice = Some(CwdChoice::Current);
                Some(self.choice)
            }
            KeyCode::Char('2') => {
                self.current_highlighted = false;
                self.choice = Some(CwdChoice::Session);
                Some(self.choice)
            }
            KeyCode::Enter if key.modifiers.is_empty() => {
                self.choice = Some(if self.current_highlighted {
                    CwdChoice::Current
                } else {
                    CwdChoice::Session
                });
                Some(self.choice)
            }
            _ => None,
        }
    }

    pub(crate) fn render(&self, area: Rect, buf: &mut Buffer) {
        Clear.render(area, buf);
        let marker = |highlighted: bool| {
            if highlighted {
                Span::from("› ").cyan()
            } else {
                Span::from("  ")
            }
        };
        let lines = vec![
            Line::from("Resume in which directory?".bold().cyan()),
            Line::from(""),
            Line::from(vec![
                marker(!self.current_highlighted),
                Span::from("Where the session worked").bold(),
                Span::from("  "),
                Span::from(self.session_cwd.clone()).dim(),
            ]),
            Line::from(vec![
                marker(self.current_highlighted),
                Span::from("Where I launched it").bold(),
                Span::from("  "),
                Span::from(self.current_cwd.clone()).dim(),
            ]),
            Line::from(""),
            Line::from(vec![
                Span::from("enter").bold(),
                Span::from(" choose  ").dim(),
                Span::from("esc").bold(),
                Span::from(" stay where I launched it").dim(),
            ]),
        ];
        Paragraph::new(lines).render(area, buf);
    }
}

#[cfg(test)]
mod tests;
