// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! A one-line prompt in `/effort`'s manner: the title and a subtitle that
//! says what to type, the field under them, what is suggested or needs
//! saying under the field, and the keys at the bottom. Enter submits what
//! is typed, unless the command's check refuses it (then the reason
//! replaces the note), and Esc cancels. A suggestion Tab takes is shown
//! under the field, and clicking the field focuses it. The command that
//! shows it may hand it its replies (`/rename`'s title and suggestion).

use std::cell::Cell;

use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseEvent};
use ratatui::layout::Rect;
use ratatui::style::Stylize;
use ratatui::text::Line;
use ratatui::widgets::Paragraph;

use super::CommandReply;
use crate::app_event::AppEventSender;
use crate::bottom_pane::{
    menu_surface_inset, menu_surface_padding_height, render_menu_surface, ActionButtons,
    BottomPaneView, CancellationEvent, TextField,
};
use crate::footer_hint::{Footer, Hint, KeyHint};
use crate::key_hint::{plain, KeyBinding};
use crate::line_truncation::truncate_line_with_ellipsis_if_overflow;
use crate::render::renderable::Renderable;
use crate::style;

/// What Enter does with the trimmed text, which is not empty.
pub(crate) type PromptSubmitted = Box<dyn Fn(&AppEventSender, String)>;

/// How the command's view takes a reply: the view, and the reply it hands
/// back when it is not its.
pub(crate) type PromptReplies = fn(&mut PromptView, CommandReply) -> Option<CommandReply>;

/// Why the trimmed text cannot be submitted, if it cannot.
pub(crate) type PromptCheck = fn(&str) -> Result<(), String>;

/// The field's indent under the title.
const INDENT: u16 = 2;

pub(crate) struct PromptView {
    buttons: ActionButtons<KeyBinding>,
    title: String,
    subtitle: String,
    placeholder: String,
    field: TextField,
    note: Option<String>,
    suggestion: Option<String>,
    app_event_tx: AppEventSender,
    on_submit: PromptSubmitted,
    on_reply: Option<PromptReplies>,
    check: Option<PromptCheck>,
    /// Why Enter did not submit what is typed; the next edit clears it.
    error: Option<String>,
    /// The field's row in the last painted frame, for the pointer.
    field_area: Cell<Rect>,
    done: bool,
}

impl PromptView {
    pub(crate) fn new(
        title: impl Into<String>,
        placeholder: impl Into<String>,
        app_event_tx: AppEventSender,
        on_submit: PromptSubmitted,
    ) -> Self {
        Self {
            title: title.into(),
            subtitle: String::new(),
            placeholder: placeholder.into(),
            buttons: Default::default(),
            field: TextField::new("", false),
            note: None,
            suggestion: None,
            app_event_tx,
            on_submit,
            on_reply: None,
            check: None,
            error: None,
            field_area: Cell::new(Rect::default()),
            done: false,
        }
    }

    pub(crate) fn with_replies(mut self, on_reply: PromptReplies) -> Self {
        self.on_reply = Some(on_reply);
        self
    }

    /// Enter submits only what `check` takes; a refusal stays in the field
    /// with its reason.
    pub(crate) fn with_check(mut self, check: PromptCheck) -> Self {
        self.check = Some(check);
        self
    }

    /// A line under the title, before the field, as `/effort`'s list has.
    pub(crate) fn with_subtitle(mut self, subtitle: impl Into<String>) -> Self {
        self.subtitle = subtitle.into();
        self
    }

    /// Replaces what is typed.
    pub(crate) fn set_text(&mut self, text: &str) {
        self.field = TextField::new(text, false);
    }

    pub(crate) fn text(&self) -> &str {
        self.field.text()
    }

    /// The line under the field.
    pub(crate) fn set_note(&mut self, note: Option<String>) {
        self.note = note;
    }

    /// What Tab puts into the field; shown under it until then.
    pub(crate) fn set_suggestion(&mut self, suggestion: Option<String>) {
        self.suggestion = suggestion;
    }

    /// The row the field is painted on inside `body`, when it fits.
    fn field_row(&self, body: Rect) -> Option<u16> {
        let row = body.y + 2 + u16::from(!self.subtitle.is_empty());
        (row < body.y + body.height).then_some(row)
    }

    /// The page's body at `width`: the title, the subtitle, a gap, the
    /// field, and the line under it.
    fn body_lines(&self, width: u16) -> (Vec<Line<'static>>, Option<u16>) {
        let mut lines = vec![Line::from(self.title.clone().bold())];
        if !self.subtitle.is_empty() {
            lines.push(Line::from(self.subtitle.clone().dim()));
        }
        lines.push(Line::default());
        let (field, cursor) = self.field.line(
            &self.placeholder,
            self.field.display(true),
            width.saturating_sub(INDENT),
        );
        // The field's row carries the accent marker (two columns, the same
        // width as the indent the cursor assumes) on the menu surface.
        let mut field_line = Line::from(vec!["› ".fg(style::accent_color()).bold()]);
        field_line.spans.extend(field.spans);
        field_line = field_line.style(style::user_message_style());
        lines.push(field_line);
        let indent = " ".repeat(INDENT as usize);
        match (&self.error, &self.suggestion, &self.note) {
            (Some(error), _, _) => lines.push(Line::from(format!("{indent}{error}")).red()),
            (None, Some(suggestion), _) => lines.push(truncate_line_with_ellipsis_if_overflow(
                Line::from(vec![
                    indent.into(),
                    "Suggested: ".dim(),
                    suggestion.clone().cyan(),
                ]),
                width.into(),
            )),
            (None, None, Some(note)) => lines.push(Line::from(format!("{indent}{note}")).dim()),
            (None, None, None) => {}
        }
        (lines, cursor)
    }

    fn key_hints(&self) -> Vec<KeyHint> {
        let mut hints = vec![Hint::keys([("esc", plain(KeyCode::Esc))], "back", 9)];
        if self.suggestion.is_some() {
            hints.push(Hint::keys(
                [("tab", plain(KeyCode::Tab))],
                "use suggestion",
                4,
            ));
        }
        if !self.field.text().trim().is_empty() {
            hints.push(Hint::keys([("enter", plain(KeyCode::Enter))], "confirm", 7));
        }
        hints
    }

    fn controls(&self, width: u16, height: u16) -> Footer<KeyBinding> {
        Footer::fit_keys(self.key_hints(), width, height)
    }
}

impl BottomPaneView for PromptView {
    fn hover_targets(&self, out: &mut Vec<Rect>) {
        self.buttons.hover_targets(out);
        let area = self.field_area.get();
        if !area.is_empty() {
            out.push(area);
        }
    }

    fn pointer_event(&mut self, mouse: MouseEvent) -> Option<KeyEvent> {
        if let Some(key) = self.buttons.key(mouse) {
            return Some(key.event());
        }
        let area = self.field_area.get();
        if !area.is_empty()
            && area.contains((mouse.column, mouse.row).into())
            && matches!(mouse.kind, ratatui::crossterm::event::MouseEventKind::Up(_))
        {
            return Some(KeyEvent::new(KeyCode::Null, KeyModifiers::NONE));
        }
        None
    }

    fn handle_key_event(&mut self, key: KeyEvent) {
        if key.kind == KeyEventKind::Release {
            return;
        }
        self.buttons.cancel();
        match key.code {
            KeyCode::Esc => self.done = true,
            KeyCode::Enter if key.modifiers == KeyModifiers::NONE => {
                let text = self.field.text().trim().to_string();
                if text.is_empty() {
                    return;
                }
                if let Some(Err(error)) = self.check.map(|check| check(&text)) {
                    self.error = Some(error);
                    return;
                }
                (self.on_submit)(&self.app_event_tx, text);
                self.done = true;
            }
            KeyCode::Tab => {
                if let Some(suggestion) = self.suggestion.take() {
                    self.set_text(&suggestion);
                }
            }
            _ => {
                self.field.input(key);
                self.error = None;
            }
        }
    }

    fn is_complete(&self) -> bool {
        self.done
    }

    fn handle_paste(&mut self, pasted: String) -> bool {
        self.field.paste(&pasted);
        self.error = None;
        true
    }

    fn take_command_reply(&mut self, reply: CommandReply) -> Option<CommandReply> {
        match self.on_reply {
            Some(on_reply) => on_reply(self, reply),
            None => Some(reply),
        }
    }

    fn on_ctrl_c(&mut self) -> CancellationEvent {
        self.done = true;
        CancellationEvent::Handled
    }
}

impl Renderable for PromptView {
    fn render(&self, area: Rect, buf: &mut Buffer) {
        self.field_area.set(Rect::default());
        if area.is_empty() {
            return;
        }
        let content = render_menu_surface(area, buf);
        if content.is_empty() {
            return;
        }
        let body = self.buttons.render(
            content,
            buf,
            INDENT,
            self.controls(content.width, content.height.saturating_sub(1)),
        );
        let (lines, _) = self.body_lines(body.width);
        Paragraph::new(lines).render(body, buf);
        if let Some(field_row) = self.field_row(body) {
            self.field_area.set(Rect {
                x: body.x + INDENT,
                y: field_row,
                width: body.width.saturating_sub(INDENT),
                height: 1,
            });
        }
    }

    fn desired_height(&self, width: u16) -> u16 {
        let inner = menu_surface_inset(Rect::new(0, 0, width, 0)).width;
        self.body_lines(inner).0.len() as u16
            + menu_surface_padding_height()
            + self.controls(inner, u16::MAX).height()
    }

    fn cursor_pos(&self, area: Rect) -> Option<(u16, u16)> {
        let content = menu_surface_inset(area);
        let controls = self.controls(content.width, content.height.saturating_sub(1));
        let body = Rect {
            height: content.height.saturating_sub(controls.height()),
            ..content
        };
        let (_, cursor) = self.body_lines(body.width);
        let column = cursor?;
        let row = self.field_row(body)?;
        (body.width > INDENT).then(|| (body.x + INDENT + column.min(body.width - INDENT - 1), row))
    }
}
