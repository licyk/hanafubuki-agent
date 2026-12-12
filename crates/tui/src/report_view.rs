//! A command result owned by its viewer. Pages are laid out at the current terminal width.
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{
    KeyCode, KeyEvent, KeyEventKind, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::layout::{Constraint, Layout, Position, Rect};
use ratatui::style::Stylize;
use ratatui::text::{Line, Span};
use ratatui::widgets::Widget;
use std::cell::{Cell, RefCell};

use crate::app_event::{AppCommand, AppEvent, AppEventSender};
use crate::bottom_pane::{BottomPaneView, CancellationEvent};
use crate::commands::CommandReply;
use crate::history_cell::HistoryCell;
use crate::keymap::{self, Action};
use crate::render::renderable::Renderable;
use crate::wrapping::word_wrap_lines;

pub(crate) struct ReportPage {
    title: String,
    rows: Box<dyn Fn(u16) -> Vec<Line<'static>> + Send + Sync>,
}

impl std::fmt::Debug for ReportPage {
    fn fmt(&self, fmt: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        fmt.debug_tuple("ReportPage").field(&self.title).finish()
    }
}

impl ReportPage {
    pub(crate) fn new(
        title: impl Into<String>,
        rows: impl Fn(u16) -> Vec<Line<'static>> + Send + Sync + 'static,
    ) -> Self {
        Self {
            title: title.into(),
            rows: Box::new(rows),
        }
    }

    pub(crate) fn lines(title: impl Into<String>, rows: Vec<Line<'static>>) -> Self {
        Self::new(title, move |_| rows.clone())
    }
}

#[derive(Clone, Copy)]
enum Control {
    Tab(usize),
    Page(bool),
    Pan(bool),
    Close,
    Copy,
    Row(usize),
}

#[derive(Default)]
struct Geometry {
    hits: Vec<(Rect, Control)>,
    body: Rect,
    rows: usize,
    overflow: u16,
    copy: String,
}

pub(crate) struct ReportView {
    title: String,
    pages: Vec<ReportPage>,
    tab: usize,
    selected: Cell<usize>,
    offset: Cell<usize>,
    horizontal: Cell<u16>,
    geometry: RefCell<Geometry>,
    complete: bool,
    request: Option<uuid::Uuid>,
    pub(crate) extension: Option<String>,
    tx: AppEventSender,
}

impl ReportView {
    pub(crate) fn new(
        title: impl Into<String>,
        pages: Vec<ReportPage>,
        tx: AppEventSender,
    ) -> Self {
        Self {
            title: title.into(),
            pages,
            tab: 0,
            selected: Cell::default(),
            offset: Cell::default(),
            horizontal: Cell::default(),
            geometry: RefCell::default(),
            complete: false,
            request: None,
            extension: None,
            tx: tx.unqueued(),
        }
    }
    pub(crate) fn pending(title: &str, id: uuid::Uuid, tx: AppEventSender) -> Self {
        let mut view = Self::new(
            title,
            vec![ReportPage::lines(
                "",
                vec![if title == "recap" {
                    "Writing a recap…"
                } else {
                    "Loading…"
                }
                .into()],
            )],
            tx,
        );
        view.request = Some(id);
        view
    }

    pub(crate) fn cell(
        title: &'static str,
        cell: Box<dyn HistoryCell>,
        tx: AppEventSender,
    ) -> Self {
        Self::new(
            title,
            vec![ReportPage::new("", move |width| cell.display_lines(width))],
            tx,
        )
    }

    pub(crate) fn with_tab(mut self, index: usize) -> Self {
        self.tab = index.min(self.pages.len().saturating_sub(1));
        self
    }

    fn activate(&mut self, action: Control) {
        match action {
            Control::Tab(tab) => {
                if self.tab != tab {
                    self.tab = tab;
                    self.selected.set(0);
                    self.offset.set(0);
                }
            }
            Control::Close => self.complete = true,
            Control::Page(down) => {
                self.move_by(down, usize::from(self.geometry.borrow().body.height.max(1)))
            }
            Control::Pan(right) => {
                let geometry = self.geometry.borrow();
                let step = (geometry.body.width / 2).max(1);
                let offset = self.horizontal.get();
                self.horizontal.set(if right {
                    offset.saturating_add(step).min(geometry.overflow)
                } else {
                    offset.saturating_sub(step)
                });
            }
            Control::Row(index) => self.selected.set(index),
            Control::Copy => {
                let text = self.geometry.borrow().copy.clone();
                if !text.is_empty() {
                    self.tx.send(AppEvent::Command(AppCommand::Copy(text)));
                }
            }
        }
    }
    fn move_by(&self, down: bool, count: usize) {
        let current = self.selected.get();
        self.selected.set(if down {
            current
                .saturating_add(count)
                .min(self.geometry.borrow().rows.saturating_sub(1))
        } else {
            current.saturating_sub(count)
        });
    }
}

impl BottomPaneView for ReportView {
    fn report_request(&self) -> Option<uuid::Uuid> {
        self.request
    }

    fn command(&self) -> Option<&str> {
        self.extension.as_deref()
    }
    fn is_report(&self) -> bool {
        true
    }
    fn take_command_reply(&mut self, reply: CommandReply) -> Option<CommandReply> {
        match reply {
            CommandReply::Report(id, pages) if self.request == Some(id) => {
                self.pages = pages;
                self.request = None;
                None
            }
            other => Some(other),
        }
    }
    fn pointer_key(&mut self, mouse: MouseEvent) -> Option<KeyCode> {
        let pos = Position::new(mouse.column, mouse.row);
        let geom = self.geometry.borrow();
        let action = match mouse.kind {
            MouseEventKind::ScrollUp | MouseEventKind::ScrollDown if geom.body.contains(pos) => {
                Control::Page(mouse.kind == MouseEventKind::ScrollDown)
            }
            MouseEventKind::Down(MouseButton::Left) => {
                geom.hits.iter().find(|(r, _)| r.contains(pos))?.1
            }
            _ if geom.body.contains(pos) => return Some(KeyCode::Null),
            _ => return None,
        };
        drop(geom);
        self.activate(action);
        Some(KeyCode::Null)
    }
    fn handle_key_event(&mut self, key: KeyEvent) {
        if key.kind == KeyEventKind::Release {
            return;
        }
        for (action, down, count) in [
            (Action::ScrollUp, false, 1),
            (Action::ScrollDown, true, 1),
            (
                Action::PageUp,
                false,
                usize::from(self.geometry.borrow().body.height.max(1)),
            ),
            (
                Action::PageDown,
                true,
                usize::from(self.geometry.borrow().body.height.max(1)),
            ),
            (Action::JumpTop, false, usize::MAX),
            (Action::JumpBottom, true, usize::MAX),
        ] {
            if keymap::matches(action, &key) {
                self.move_by(down, count);
                return;
            }
        }
        let n = self.pages.len().max(1);
        match key.code {
            KeyCode::Left | KeyCode::Right if self.title == "diff" => {
                self.activate(Control::Pan(key.code == KeyCode::Right))
            }
            KeyCode::Tab | KeyCode::Right => self.activate(Control::Tab((self.tab + 1) % n)),
            KeyCode::BackTab | KeyCode::Left => self.activate(Control::Tab((self.tab + n - 1) % n)),
            KeyCode::Esc => self.activate(Control::Close),
            KeyCode::Char('y') => self.activate(Control::Copy),
            _ => {}
        }
    }
    fn is_complete(&self) -> bool {
        self.complete
    }
    fn on_ctrl_c(&mut self) -> CancellationEvent {
        self.complete = true;
        CancellationEvent::Handled
    }
}

impl Renderable for ReportView {
    fn desired_height(&self, width: u16) -> u16 {
        let count = self.pages.get(self.tab).map_or(0, |p| {
            (p.rows)(width)
                .iter()
                .map(|l| l.width().max(1).div_ceil(usize::from(width.max(1))))
                .sum::<usize>()
        });
        u16::try_from(count).unwrap_or(u16::MAX).saturating_add(4)
    }
    fn render(&self, area: Rect, buf: &mut Buffer) {
        ratatui::widgets::Clear.render(area, buf);
        buf.set_style(area, crate::style::user_message_style());
        let tabs_visible = self.pages.len() > 1;
        let [header, tabs, body, footer] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(u16::from(tabs_visible)),
            Constraint::Min(0),
            Constraint::Length(1),
        ])
        .areas(area);
        let mut geom = Geometry {
            body,
            ..Default::default()
        };
        Line::from(format!("/{}", self.title).bold()).render(header, buf);
        if tabs_visible {
            let labels: Vec<_> = self
                .pages
                .iter()
                .map(|p| format!(" {} ", p.title))
                .collect();
            let mut start = 0;
            while start < self.tab
                && labels[start..=self.tab]
                    .iter()
                    .map(|l| unicode_width::UnicodeWidthStr::width(l.as_str()))
                    .sum::<usize>()
                    > usize::from(tabs.width)
            {
                start += 1;
            }
            let mut x = tabs.x;
            for (i, label) in labels.into_iter().enumerate().skip(start) {
                let span = Span::styled(label, crate::style::section_tab_style(i == self.tab));
                let width = (span.width() as u16).min(tabs.right() - x);
                if width == 0 {
                    break;
                }
                let rect = Rect::new(x, tabs.y, width, tabs.height);
                span.render(rect, buf);
                geom.hits.push((rect, Control::Tab(i)));
                x += width;
            }
        }
        let logical = self
            .pages
            .get(self.tab)
            .map(|p| (p.rows)(body.width.max(1)))
            .unwrap_or_default();
        let mut rows = Vec::new();
        for line in logical {
            let index = rows.len();
            let value = line.to_string();
            if self.title == "diff" {
                let overflow = line.width().saturating_sub(usize::from(body.width));
                geom.overflow = geom
                    .overflow
                    .max(u16::try_from(overflow).unwrap_or(u16::MAX));
                rows.push(line);
            } else {
                rows.extend(word_wrap_lines([line], usize::from(body.width.max(1))));
            }
            if rows.len() == index {
                rows.push(Line::default())
            }
            let chosen = self.selected.get();
            if (index..rows.len()).contains(&chosen) {
                geom.copy = value;
            }
        }
        self.horizontal
            .set(self.horizontal.get().min(geom.overflow));
        geom.rows = rows.len();
        let selected = self.selected.get().min(rows.len().saturating_sub(1));
        self.selected.set(selected);
        let height = usize::from(body.height.max(1));
        let offset = self
            .offset
            .get()
            .min(selected)
            .max(selected.saturating_add(1).saturating_sub(height))
            .min(rows.len().saturating_sub(height));
        self.offset.set(offset);
        for (i, line) in rows
            .into_iter()
            .enumerate()
            .skip(offset)
            .take(usize::from(body.height))
        {
            let rect = Rect::new(body.x, body.y + (i - offset) as u16, body.width, 1);
            let line = if i == selected {
                buf.set_style(rect, crate::style::selection_style());
                line.bold()
            } else {
                line
            };
            if self.horizontal.get() == 0 {
                line.render(rect, buf);
            } else {
                ratatui::widgets::Paragraph::new(line)
                    .scroll((0, self.horizontal.get()))
                    .render(rect, buf);
            }
            geom.hits.push((rect, Control::Row(i)));
        }
        use crate::footer_hint::{shortcut, HintLine};
        let mut hints = vec![(shortcut("esc", "close"), Control::Close)];
        for (action, label, control) in [
            (Action::PageUp, "up", Control::Page(false)),
            (Action::PageDown, "down", Control::Page(true)),
        ] {
            if let Some(key) = keymap::hint(action) {
                hints.push((shortcut(&Span::from(key).content, label), control));
            }
        }
        if geom.overflow > 0 {
            hints.push((shortcut("←", "left"), Control::Pan(false)));
            hints.push((shortcut("→", "right"), Control::Pan(true)));
        }
        if tabs_visible {
            hints.push((
                shortcut("tab", "next"),
                Control::Tab((self.tab + 1) % self.pages.len()),
            ));
        }
        if !geom.copy.is_empty() {
            hints.push((shortcut("y", "copy"), Control::Copy));
        }
        let (labels, actions): (Vec<_>, Vec<_>) = hints.into_iter().unzip();
        let hints = if footer.width < (labels[0].width() + 2) as u16 {
            HintLine::new(
                [Line::from(crate::key_hint::key_label_spans("esc"))],
                footer.width,
            )
        } else {
            HintLine::new(labels, footer.width)
        };
        hints.line.render(footer, buf);
        for (columns, action) in hints.items.into_iter().zip(actions) {
            let rect = Rect::new(
                footer.x + columns.start,
                footer.y,
                columns.end - columns.start,
                footer.height,
            );
            geom.hits.push((rect, action));
        }
        *self.geometry.borrow_mut() = geom;
    }
}

#[cfg(test)]
mod tests;

pub(crate) fn extension_page(
    page: hanafubuki_agent_app_server_protocol::extensions::ReportPage,
) -> ReportPage {
    let clean =
        |text: &str| hanafubuki_agent_foundation::terminal_text::render_plain_text(text.as_bytes());
    let mut lines = Vec::new();
    for row in page.rows {
        let text = match row.label {
            Some(label) => format!("{label}  {}", row.text),
            None => row.text,
        };
        lines.extend(
            clean(&text)
                .split('\n')
                .map(|line| Line::from(line.to_owned())),
        );
    }
    ReportPage::lines(clean(&page.title), lines)
}
