// Modified from OpenAI Codex cf3ff1530d82 (Apache-2.0).

use std::{cell::RefCell, ops::Range, rc::Rc};

use ratatui::{
    buffer::Buffer,
    crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseEvent, MouseEventKind},
    layout::Rect,
    style::Stylize,
    text::Line,
    widgets::{Paragraph, Widget},
};

use super::{Pending, QuestionAction, State};
use crate::bottom_pane::{BottomPaneView, CancellationEvent};
use crate::keymap::{self, Action};
use crate::render::renderable::Renderable;

use crate::wrapping::{word_wrap_lines, RtOptions};

/// Geometry of the last frame also tells which part of a long suggestion
/// the person could read before it is submitted in their name.
#[derive(Default)]
struct Viewport {
    buttons: crate::bottom_pane::ActionButtons<crate::key_hint::KeyBinding>,
    id: String,
    width: u16,
    top: usize,
    height: usize,
    rows: Vec<Range<usize>>,
    hits: Vec<(Rect, usize)>,
    press: crate::interaction::Press<usize>,
    seen: Vec<usize>,
    list: Rect,
    input: Rect,
    focus: Option<usize>,
}

pub(super) struct Editor {
    state: Rc<RefCell<State>>,
    viewport: RefCell<Viewport>,
    done: bool,
    other_shortcut: Option<KeyCode>,
    chords: keymap::ChordState,
}

impl Editor {
    pub(super) fn new(state: Rc<RefCell<State>>) -> Self {
        Self {
            state,
            viewport: Default::default(),
            done: false,
            other_shortcut: None,
            chords: Default::default(),
        }
    }

    fn hints(state: &State, width: u16, height: u16) -> crate::footer_hint::KeyFooter {
        use crate::footer_hint::{Footer, Hint};
        use crate::key_hint::plain;
        let free = state
            .pending
            .get(state.index)
            .filter(|q| q.selected == q.options.len());
        if free.is_some_and(|q| q.draft.paste_pending()) {
            return Footer::fit(
                vec![
                    Hint {
                        line: Line::from("Reading paste").dim(),
                        action: None,
                        priority: 2,
                    },
                    Hint::key("esc", "cancel", Some(plain(KeyCode::Esc)), 9),
                ],
                width,
                height,
            );
        }
        let mut hints = Vec::new();
        let mut push =
            |action, label: &str, priority| hints.extend(Hint::bound(action, label, priority));
        push(Action::Submit, "send", 7);
        push(Action::Queue, "queue", 5);
        push(Action::SkipQuestion, "skip", 4);
        push(Action::EditQueuedMessage, "next", 2);
        push(Action::PromptStackBack, "previous", 2);
        if free.is_some_and(|q| q.draft.editing()) {
            hints.insert(0, Hint::key("esc", "normal", Some(plain(KeyCode::Esc)), 9));
        } else if state.esc_back {
            hints.insert(0, Hint::key("esc", "back", Some(plain(KeyCode::Esc)), 9));
        } else {
            push(Action::InterruptTurn, "interrupt", 9);
        }
        if let Some(label) = free.and_then(|q| q.draft.vim_label()) {
            hints.insert(
                0,
                Hint {
                    line: Line::from(label.to_owned()).dim(),
                    action: None,
                    priority: 6,
                },
            );
        }
        let mut hints = hints.into_iter().map(Hint::grouped).collect::<Vec<_>>();
        hints.push(Hint::keys(
            [
                ("pgup", plain(KeyCode::PageUp)),
                ("pgdn", plain(KeyCode::PageDown)),
            ],
            "scroll",
            3,
        ));
        Footer::fit_keys(hints, width, height)
    }

    fn select(&mut self, index: usize) {
        let mut state = self.state.borrow_mut();
        let i = state.index;
        if let Some(q) = state.pending.get_mut(i) {
            q.selected = index.min(q.options.len());
            self.viewport.get_mut().focus = Some(q.selected);
        }
    }

    fn submit(&mut self, queue: bool) {
        let mut state = self.state.borrow_mut();
        let Some(q) = state.pending.get(state.index) else {
            return;
        };
        let vp = self.viewport.get_mut();
        if q.selected < q.options.len() {
            let Some(lines) = vp.rows.get(q.selected).filter(|_| vp.id == q.id) else {
                return;
            };
            if vp.seen[q.selected] < lines.len() {
                vp.top = lines.start + vp.seen[q.selected];
                vp.focus = None;
                return;
            }
        }
        state.action = Some(QuestionAction::Answer { queue });
    }

    fn leave(&mut self) {
        let mut state = self.state.borrow_mut();
        state.expanded = false;
        state.recall = None;
        self.done = true;
    }

    fn layout(q: &Pending, width: u16) -> (Vec<Line<'static>>, Vec<Range<usize>>) {
        let mut lines = Vec::new();
        crate::markdown::append_markdown(
            &q.title,
            Some(usize::from(width.max(1))),
            None,
            &mut lines,
        );
        lines.push(Line::default());
        let mut rows = Vec::new();
        for (index, option) in q
            .options
            .iter()
            .map(String::as_str)
            .chain((!q.options.is_empty()).then_some("Your own answer"))
            .enumerate()
        {
            let start = lines.len();
            let selected = index == q.selected;
            let mut prefix = format!("{} {}. ", if selected { "›" } else { " " }, index + 1);
            if prefix.chars().count() >= usize::from(width) {
                prefix.clear();
            }
            let opts = RtOptions::new(usize::from(width.max(1)))
                .initial_indent(Line::from(prefix.clone()))
                .subsequent_indent(Line::from(" ".repeat(prefix.chars().count())));
            let wrapped = word_wrap_lines(
                option.split('\n').map(|part| Line::from(part.to_owned())),
                opts,
            );
            lines.extend(
                wrapped
                    .into_iter()
                    .map(|line| if selected { line.cyan() } else { line }),
            );
            rows.push(start..lines.len());
        }
        (lines, rows)
    }

    fn scroll(&mut self, down: bool) {
        let vp = self.viewport.get_mut();
        let step = vp.height.saturating_sub(1).max(1);
        vp.top = if down {
            vp.top.saturating_add(step)
        } else {
            vp.top.saturating_sub(step)
        };
        vp.focus = None;
    }
}

impl BottomPaneView for Editor {
    fn captures_keys(&self) -> bool {
        true
    }
    fn is_complete(&self) -> bool {
        self.done || self.state.borrow().pending.is_empty()
    }
    fn on_ctrl_c(&mut self) -> CancellationEvent {
        self.leave();
        CancellationEvent::Handled
    }
    fn handle_paste(&mut self, pasted: String) -> bool {
        let mut state = self.state.borrow_mut();
        let i = state.index;
        let Some(q) = state.pending.get_mut(i) else {
            return false;
        };
        q.selected = q.options.len();
        q.draft.paste(pasted);
        self.viewport.get_mut().focus = Some(q.selected);
        true
    }
    fn handle_key_event(&mut self, key: KeyEvent) {
        if key.kind == KeyEventKind::Release
            || (key.kind == KeyEventKind::Repeat && self.other_shortcut == Some(key.code))
        {
            return;
        }
        let mut state = self.state.borrow_mut();
        let i = state.index;
        self.viewport.get_mut().press.cancel();
        self.viewport.get_mut().buttons.cancel();
        self.other_shortcut = None;
        let esc_back = state.esc_back;
        let len = state.pending.len();
        let Some(q) = state.pending.get_mut(i) else {
            return;
        };
        let free = q.selected == q.options.len();
        let vim = if free { q.draft.vim_contexts() } else { &[] };
        let now = std::time::Instant::now();
        let key = match self
            .chords
            .feed_question(&keymap::current(), &key, vim, now)
        {
            keymap::ChordStep::Pass => key,
            keymap::ChordStep::Complete(token) => token,
            _ => return,
        };
        if free && key.code == KeyCode::Esc && q.draft.cancel_edit() {
            return;
        }
        if free
            && q.draft.paste_pending()
            && (keymap::matches(Action::Submit, &key) || keymap::matches(Action::Queue, &key))
        {
            return;
        }
        if free && q.draft.vim_key(key, now) {
            return;
        }
        let next = q.selected.saturating_add(1) % (q.options.len() + 1);
        let prev = q.selected.checked_sub(1).unwrap_or(q.options.len());
        if keymap::matches(Action::EditQueuedMessage, &key) {
            if i + 1 < len {
                state.index += 1;
            } else {
                state.action = Some(QuestionAction::EditQueued);
            }
            return;
        }
        if keymap::matches(Action::PromptStackBack, &key) {
            if i == 0 {
                drop(state);
                self.leave();
            } else {
                state.index -= 1;
            }
            return;
        }
        if keymap::matches(Action::SkipQuestion, &key) {
            state.remove_current();
            return;
        }
        if key.code == KeyCode::Esc && esc_back {
            drop(state);
            self.leave();
            return;
        }
        if keymap::matches(Action::InterruptTurn, &key) {
            state.action = Some(QuestionAction::Interrupt);
            return;
        }
        let queue = keymap::matches(Action::Queue, &key);
        if queue || keymap::matches(Action::Submit, &key) {
            drop(state);
            if key.kind == KeyEventKind::Press {
                self.submit(queue);
            }
            return;
        }
        if keymap::matches(Action::PasteImage, &key) {
            q.selected = q.options.len();
            self.viewport.get_mut().focus = Some(q.selected);
            q.draft.input(key);
            return;
        }
        match (key.code, key.modifiers) {
            (KeyCode::PageDown, _) => {
                drop(state);
                self.scroll(true)
            }
            (KeyCode::PageUp, _) => {
                drop(state);
                self.scroll(false)
            }
            (KeyCode::Down, KeyModifiers::NONE) if !q.options.is_empty() => {
                drop(state);
                self.select(next)
            }
            (KeyCode::Up, KeyModifiers::NONE) if !q.options.is_empty() => {
                drop(state);
                self.select(prev)
            }
            (KeyCode::Char(c @ '1'..='9'), KeyModifiers::NONE)
                if !free && usize::from(c as u8 - b'1') <= q.options.len() =>
            {
                if key.kind != KeyEventKind::Press {
                    return;
                }
                let index = usize::from(c as u8 - b'1');
                let other = index == q.options.len();
                drop(state);
                self.select(index);
                if other {
                    self.other_shortcut = Some(key.code);
                } else {
                    self.submit(false);
                }
            }
            (KeyCode::Char(_), mods)
                if !free
                    && (matches!(mods, KeyModifiers::NONE | KeyModifiers::SHIFT)
                        || crate::key_hint::is_altgr(mods)) =>
            {
                q.selected = q.options.len();
                self.viewport.get_mut().focus = Some(q.selected);
                q.draft.input(key);
            }
            _ if free => q.draft.input(key),
            _ => {}
        }
    }
    fn hover_targets(&self, out: &mut Vec<Rect>) {
        self.viewport.borrow().buttons.hover_targets(out);
        out.extend(self.viewport.borrow().hits.iter().map(|(rect, _)| *rect));
    }
    fn pointer_event(&mut self, mouse: MouseEvent) -> Option<KeyEvent> {
        let vp = self.viewport.get_mut();
        {
            let state = self.state.borrow();
            if state.pending.get(state.index).is_none_or(|q| q.id != vp.id) {
                vp.press.cancel();
                vp.buttons.cancel();
                return None;
            }
        }
        let index = vp.press.click(mouse, &vp.hits);
        if let Some(key) = vp.buttons.key(mouse) {
            return Some(key.event());
        }
        if !vp.list.contains((mouse.column, mouse.row).into()) {
            return None;
        }
        match mouse.kind {
            MouseEventKind::ScrollUp => Some(KeyCode::PageUp),
            MouseEventKind::ScrollDown => Some(KeyCode::PageDown),
            MouseEventKind::Up(_) => {
                self.select(index?);
                Some(KeyCode::Null)
            }
            _ => None,
        }
        .map(KeyEvent::from)
    }
}

impl Renderable for Editor {
    fn desired_height(&self, width: u16) -> u16 {
        let state = self.state.borrow();
        let Some(q) = state.pending.get(state.index) else {
            return 0;
        };
        let (lines, _) = Self::layout(q, width);
        let draft = if q.selected == q.options.len() {
            q.draft.desired_height(width.max(1))
        } else {
            0
        };
        u16::try_from(lines.len())
            .unwrap_or(u16::MAX)
            .saturating_add(draft)
            .saturating_add(1)
            .saturating_add(Self::hints(&state, width, u16::MAX).height())
    }
    fn cursor_pos(&self, _: Rect) -> Option<(u16, u16)> {
        let state = self.state.borrow();
        let q = state.pending.get(state.index)?;
        let area = self.viewport.borrow().input;
        (!area.is_empty() && q.selected == q.options.len())
            .then(|| q.draft.cursor_pos(area))
            .flatten()
    }
    fn render(&self, area: Rect, buf: &mut Buffer) {
        let state = self.state.borrow();
        let mut vp = self.viewport.borrow_mut();
        vp.hits.clear();
        vp.buttons.clear();
        vp.list = Rect::default();
        vp.input = Rect::default();
        let Some(q) = state.pending.get(state.index).filter(|_| !area.is_empty()) else {
            return;
        };
        let title = u16::from(area.height >= 3);
        Line::from(format!(
            "Question {} of {}",
            state.index + 1,
            state.pending.len()
        ))
        .bold()
        .render(
            Rect {
                height: title,
                ..area
            },
            buf,
        );
        let hints = Self::hints(&state, area.width, area.height - title - 1);
        let body = Rect::new(
            area.x,
            area.y + title,
            area.width,
            area.height - title - hints.height(),
        );
        let input_height = if q.selected == q.options.len() {
            q.draft
                .desired_height(body.width.max(1))
                .max(1)
                .min(body.height / 2 + body.height % 2)
        } else {
            0
        };
        let list = Rect {
            height: body.height - input_height,
            ..body
        };
        let input = Rect::new(body.x, list.bottom(), body.width, input_height);
        let (lines, rows) = Self::layout(q, list.width);
        if vp.id != q.id || vp.width != area.width {
            *vp = Viewport {
                id: q.id.clone(),
                width: area.width,
                seen: vec![0; rows.len()],
                ..Default::default()
            };
        }
        vp.list = list;
        vp.input = input;
        vp.height = usize::from(list.height);
        if let Some(range) = vp.focus.take().and_then(|i| rows.get(i)) {
            if range.start < vp.top || range.end > vp.top.saturating_add(vp.height) {
                vp.top = range.start;
            }
        }
        vp.top = vp.top.min(lines.len().saturating_sub(vp.height));
        let end = vp.top + vp.height;
        let top = vp.top;
        for (i, range) in rows.iter().enumerate() {
            let start = range.start.max(top);
            let limit = range.end.min(end);
            if limit > start {
                vp.hits.push((
                    Rect::new(
                        list.x,
                        list.y + (start - top) as u16,
                        list.width,
                        (limit - start) as u16,
                    ),
                    i,
                ));
            }
            let next = range.start + vp.seen[i];
            if top <= next && next < end {
                vp.seen[i] += lines[next..range.end.min(end)]
                    .iter()
                    .take_while(|line| line.width() <= usize::from(list.width))
                    .count();
            }
        }
        vp.rows = rows;
        Paragraph::new(
            lines
                .into_iter()
                .skip(top)
                .take(vp.height)
                .collect::<Vec<_>>(),
        )
        .render(list, buf);
        if !input.is_empty() {
            q.draft.render(input, buf);
        }
        if q.selected == q.options.len() && q.draft.text().is_empty() && !q.draft.query_open() {
            Line::from("Type your answer").dim().render(input, buf);
        }
        let footer = Rect::new(area.x, body.bottom(), area.width, hints.height());
        vp.buttons.render(footer, buf, 0, hints);
    }
}
