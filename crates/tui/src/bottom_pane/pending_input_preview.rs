// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! What the person sent that the conversation has not taken yet, shown
//! above the composer (Codex's `pending_input_preview.rs`): the steering
//! messages the running turn reads at its next step, with the key that
//! interrupts it to send them at once; the messages sent at the turn's end
//! (sent while a review ran, or a steer that did not reach the turn); and
//! the messages queued with Tab, with the key that puts the last one back
//! in the composer. Optional questions share this preview without taking focus.

use crate::footer_hint::{Hint, KeyFooter};
use crate::key_hint::KeyBinding;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Stylize;
use ratatui::text::Line;

use crate::keymap::Action;
use crate::render::renderable::Renderable;
use crate::wrapping::{word_wrap_lines, RtOptions};

/// The lines of a message shown; a longer one ends with `…`.
const PREVIEW_LINE_LIMIT: usize = 3;

/// The messages waiting, oldest first in each group.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct PendingInput {
    /// Sent with Enter, not yet read by the running turn.
    pub(crate) steers: Vec<String>,
    /// Sent once the turn (or the review) ends, together.
    pub(crate) held: Vec<String>,
    pub(crate) sending: Vec<String>,
    /// Queued with Tab, each starting a turn of its own.
    pub(crate) queued: Vec<String>,
    pub(crate) local: Vec<String>,
    /// Whether Shift+Left takes one of `steers` back: the turn still runs
    /// and one of them waits for it to send it.
    pub(crate) steer_is_editable: bool,
    pub(crate) questions: usize,
    pub(crate) question_deadline: Option<std::time::Instant>,
}

#[derive(Default)]
pub(super) struct Preview {
    pub(super) input: PendingInput,
    pub(super) controls: std::cell::RefCell<Vec<(Rect, KeyBinding)>>,
    hint_rendered: std::cell::Cell<bool>,
    pub(super) shortcuts: std::cell::Cell<bool>,
}

impl super::BottomPane {
    pub(crate) fn take_steer_hint_draw(&self) -> bool {
        self.pending_input.hint_rendered.take()
    }

    pub(crate) fn append_question_drafts(&mut self, drafts: &str) {
        self.composer.append_question_drafts(drafts);
        self.request_redraw();
    }
}

impl PendingInput {
    pub(crate) fn is_empty(&self) -> bool {
        self.sending.is_empty()
            && self.steers.is_empty()
            && self.held.is_empty()
            && self.queued.is_empty()
            && self.local.is_empty()
            && self.questions == 0
    }

    fn layout(&self, width: u16, shortcuts: bool) -> (KeyFooter, Option<u16>) {
        let mut preview = KeyFooter::plain(vec![]);
        if self.is_empty() || width < 4 {
            return (preview, None);
        }
        if self.questions > 0 {
            let noun = if self.questions == 1 {
                "question"
            } else {
                "questions"
            };
            let timer = self
                .question_deadline
                .and_then(|deadline| deadline.checked_duration_since(std::time::Instant::now()))
                .filter(|remaining| remaining.as_secs() < 20)
                .map(|remaining| format!(" · {}s", remaining.as_secs() + 1))
                .unwrap_or_default();
            preview
                .lines
                .push(Line::from(format!("? {} {noun}{timer}", self.questions)).cyan());
            if shortcuts {
                if let Some(hint) = Hint::bound(Action::EditQueuedMessage, "to answer", 7) {
                    preview.append(&hint, width);
                }
            }
        }
        let interrupt = shortcuts
            .then(|| {
                Hint::bound(
                    Action::InterruptTurn,
                    "to interrupt and send immediately",
                    9,
                )
            })
            .flatten();
        let hint_end = push_section(
            &mut preview,
            width,
            "Messages to be submitted after next tool call",
            &self.steers,
            false,
            interrupt,
        );
        for (header, messages, italic) in [
            ("Messages to be submitted at end of turn", &self.held, false),
            ("Queued follow-up inputs", &self.queued, true),
            ("Sending to server", &self.sending, false),
            ("Waiting for this terminal", &self.local, true),
        ] {
            push_section(&mut preview, width, header, messages, italic, None);
        }
        if shortcuts && self.questions == 0 {
            let label = if !self.queued.is_empty() || !self.local.is_empty() {
                Some("edit last queued message")
            } else if self.steer_is_editable {
                Some("edit last pending message")
            } else {
                None
            };
            if let Some(hint) =
                label.and_then(|label| Hint::bound(Action::EditQueuedMessage, label, 5))
            {
                stack_control(&mut preview, hint, width, 4);
            }
        }
        (preview, hint_end)
    }
}

fn stack_control(preview: &mut KeyFooter, hint: Hint<KeyBinding>, width: u16, indent: u16) {
    let indent = if width > 12 { indent } else { 0 };
    let mut control = KeyFooter::fit(vec![hint], width - indent, u16::MAX);
    for line in &mut control.lines {
        line.spans.insert(0, " ".repeat(usize::from(indent)).into());
    }
    for (r, _) in &mut control.hits {
        r.x += indent;
    }
    preview.stack(control);
}

fn push_section(
    preview: &mut KeyFooter,
    width: u16,
    header: &str,
    messages: &[String],
    italic: bool,
    hint: Option<Hint<KeyBinding>>,
) -> Option<u16> {
    if messages.is_empty() {
        return None;
    }
    if !preview.lines.is_empty() {
        preview.lines.push(Line::default());
    }
    preview.lines.extend(word_wrap_lines(
        [Line::from(vec!["• ".dim(), header.to_string().into()])],
        RtOptions::new(usize::from(width)).subsequent_indent(Line::from("  ")),
    ));
    let header_end = hint.and_then(|hint| {
        let before = preview.hits.len();
        if preview
            .lines
            .last()
            .is_some_and(|line| line.width() + 3 + hint.line.width() <= usize::from(width))
        {
            preview.append(&hint, width);
        } else {
            stack_control(preview, hint, width, 2);
        }
        (preview.hits.len() > before).then(|| preview.height())
    });
    let lines = &mut preview.lines;
    let width = usize::from(width);
    for message in messages {
        let source = message.lines().take(PREVIEW_LINE_LIMIT + 1).map(|line| {
            let span = line.to_string().dim();
            Line::from(if italic { span.italic() } else { span })
        });
        let wrapped = word_wrap_lines(
            source,
            RtOptions::new(width)
                .initial_indent(Line::from("  ↳ ".dim()))
                .subsequent_indent(Line::from("    ")),
        );
        let more = wrapped.len() > PREVIEW_LINE_LIMIT;
        lines.extend(wrapped.into_iter().take(PREVIEW_LINE_LIMIT));
        if more {
            let ellipsis = "    …".dim();
            lines.push(Line::from(if italic {
                ellipsis.italic()
            } else {
                ellipsis
            }));
        }
    }
    header_end
}

impl Renderable for Preview {
    fn render(&self, area: Rect, buf: &mut Buffer) {
        let (footer, hint_end) = self.input.layout(area.width, self.shortcuts.get());
        self.hint_rendered
            .set(hint_end.is_some_and(|end| end <= area.height));
        self.controls.replace(footer.paint(area, buf));
    }
    fn desired_height(&self, width: u16) -> u16 {
        self.input.layout(width, self.shortcuts.get()).0.height()
    }
}

#[cfg(test)]
mod tests;
