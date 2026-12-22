// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! Captures a key, a chord or a leader chord inside `/keymap` (Codex's
//! `keymap_setup/capture.rs`). The view takes every key as it is pressed,
//! before any binding; Esc cancels. A key that cannot be bound, or that
//! conflicts, is refused in the view with the reason, and another can be
//! tried.

use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind};
use ratatui::layout::Rect;
use ratatui::style::Stylize;
use ratatui::text::Line;
use ratatui::widgets::{Paragraph, Widget, Wrap};

use super::save;
use crate::app_event::AppEventSender;
use crate::bottom_pane::{render_menu_surface, BottomPaneView, CancellationEvent};
use crate::keymap::{self, parse_keys, Action, Binding, KeyStroke};
use crate::render::renderable::Renderable;

/// What is captured.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Capture {
    Key,
    Chord,
    Leader,
}

pub(super) struct KeymapCapture {
    buttons: crate::bottom_pane::ActionButtons,
    title: String,
    current: String,
    apply: Box<dyn Fn(Binding) -> Result<(), String>>,
    capture: Capture,
    /// The new binding is added to the action's keys, not put in their
    /// place.
    add: bool,
    first: Option<KeyStroke>,
    error: Option<String>,
    /// How the capture ended, when it has.
    ended: Option<Ended>,
}

/// The two ways a capture ends: the binding was saved, or it was left.
pub(super) enum Ended {
    Saved,
    Cancelled,
}

impl KeymapCapture {
    pub(super) fn new(action: Action, capture: Capture, add: bool, tx: AppEventSender) -> Self {
        let keymap = keymap::current();
        Self::with_callback(
            action.path(),
            keymap.label(action),
            capture,
            add,
            move |binding| {
                let mut bindings = if add {
                    keymap::current().bindings(action).to_vec()
                } else {
                    Vec::new()
                };
                if !bindings.contains(&binding) {
                    bindings.push(binding);
                }
                parse_keys(action, &[binding.spec()])
                    .and_then(|_| save(&tx, action, Some(bindings)))
            },
        )
    }
    pub(super) fn with_callback(
        title: String,
        current: String,
        capture: Capture,
        add: bool,
        apply: impl Fn(Binding) -> Result<(), String> + 'static,
    ) -> Self {
        Self {
            title,
            current,
            apply: Box::new(apply),
            buttons: Default::default(),
            capture,
            add,
            first: None,
            error: None,
            ended: None,
        }
    }

    fn controls(width: u16, height: u16) -> crate::footer_hint::Footer<KeyCode> {
        crate::footer_hint::Footer::fit(
            vec![crate::footer_hint::Hint::key(
                "esc",
                "cancel",
                Some(KeyCode::Esc),
                9,
            )],
            width,
            height,
        )
    }

    fn lines(&self) -> Vec<Line<'static>> {
        let keymap = keymap::current();
        let instructions = match (self.capture, self.first) {
            (Capture::Key, _) => "Press the new key now.".to_string(),
            (Capture::Chord, None) => "Press the first key, then the second.".to_string(),
            (Capture::Chord, Some(first)) => {
                format!("First key: {}. Press the second key.", first.spec())
            }
            (Capture::Leader, _) => format!(
                "Press the key that follows the leader ({}).",
                keymap.label(Action::Leader)
            ),
        };
        let mut lines = vec![
            Line::from(
                format!(
                    "{} {}",
                    if self.add {
                        "Add a key to"
                    } else {
                        "New key for"
                    },
                    self.title
                )
                .bold(),
            ),
            Line::from(vec!["Now: ".dim(), self.current.clone().cyan()]),
            Line::from(instructions.dim()),
        ];
        lines.extend(self.error.clone().map(|error| Line::from(error.red())));
        lines
    }

    /// The binding pressed: the action's keys with it saved, or why not.
    fn captured(&mut self, binding: Binding) {
        let result = (self.apply)(binding);
        match result {
            Ok(()) => self.ended = Some(Ended::Saved),
            Err(error) => self.error = Some(error),
        }
    }

    /// Whether the capture has ended, and how.
    pub(super) fn take_ended(&mut self) -> Option<Ended> {
        self.ended.take()
    }
}

impl BottomPaneView for KeymapCapture {
    fn hover_targets(&self, out: &mut Vec<ratatui::layout::Rect>) {
        self.buttons.hover_targets(out);
    }

    fn pointer_key(&mut self, mouse: ratatui::crossterm::event::MouseEvent) -> Option<KeyCode> {
        self.buttons.key(mouse)
    }

    fn handle_key_event(&mut self, key: KeyEvent) {
        if key.kind != KeyEventKind::Press {
            return;
        }
        self.buttons.cancel();
        if key.code == KeyCode::Esc && key.modifiers.is_empty() {
            self.ended = Some(Ended::Cancelled);
            return;
        }
        let Some(stroke) = KeyStroke::of(&key) else {
            self.error = Some("That key cannot be bound.".to_string());
            return;
        };
        self.error = None;
        match (self.capture, self.first.take()) {
            (Capture::Key, _) => self.captured(Binding::Key(stroke)),
            (Capture::Leader, _) => self.captured(Binding::Leader(stroke)),
            (Capture::Chord, None) => self.first = Some(stroke),
            (Capture::Chord, Some(first)) => self.captured(Binding::Chord(first, stroke)),
        }
    }

    fn is_complete(&self) -> bool {
        self.ended.is_some()
    }

    fn on_ctrl_c(&mut self) -> CancellationEvent {
        self.ended = Some(Ended::Cancelled);
        CancellationEvent::Handled
    }

    fn captures_keys(&self) -> bool {
        true
    }
}

impl Renderable for KeymapCapture {
    fn render(&self, area: Rect, buf: &mut Buffer) {
        let content = render_menu_surface(area, buf);
        let body = self.buttons.render(
            content,
            buf,
            0,
            Self::controls(content.width, content.height.saturating_sub(1)),
        );
        Paragraph::new(self.lines())
            .wrap(Wrap { trim: false })
            .render(body, buf);
    }

    fn desired_height(&self, width: u16) -> u16 {
        let width = width.saturating_sub(4).max(1);
        let rows: u16 = self
            .lines()
            .iter()
            .map(|line| (line.width() as u16).div_ceil(width).max(1))
            .sum();
        rows.saturating_add(2)
            .saturating_add(Self::controls(width, u16::MAX).height())
    }
}
