// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! The owned transcript (Codex's `app/owned_transcript.rs`): the session's
//! cells, the live ones changing in place among them, in a transcript view
//! filling the screen above the chat (the bottom pane), and the view's
//! share of the keys.
//!
//! Each frame syncs the view with the cells, paints the view, then the
//! chat with the view's hints below its status line, and puts the follow-latest control
//! (or, for a few seconds, the last copy's notice) in the blank row above
//! the composer.
//!
//! Keys: while a popup, an approval or a question is open, the chat has
//! them but for a copy of the view's selection. Otherwise the view's
//! selection, search and activity focus take theirs first; Ctrl+T toggles
//! the detailed presentation (Esc leaves it); plain Enter on an empty
//! composer returns a scrolled view to the latest output; the view's own
//! keys (paging, the jumps, F3, F4, Ctrl+Space, Esc while scrolled) go to
//! it, and the rest to the composer. Before all of these, Esc on an empty
//! composer primes editing an earlier message, which takes the keys while
//! it browses (`backtrack`). With a second conversation open, the screen
//! is shared by panes (`workspace`), each painted as above. Codex's
//! composer selection, turn tips, link hover and keymap are not ported.

use std::io::{self, Write};
use std::sync::Arc;
use std::time::{Duration, Instant};

use ratatui::backend::Backend;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::layout::Rect;
use ratatui::style::Stylize;
use ratatui::text::Line;
use ratatui::widgets::Widget;

use super::{is_transcript_key, App, LIVE_TICK, VIEW_TICK};
use crate::chatwidget::ChatWidget;
use crate::history_cell::HistoryCell;
use crate::render::renderable::Renderable;
use crate::text_selection::is_copy_key;
use crate::transcript_view::TranscriptView;
use crate::tui::Tui;

/// How long a copy's notice stays.
pub(super) const COPY_NOTICE: Duration = Duration::from_secs(3);

impl App {
    /// Takes the alternate screen for the run, the pointer with it.
    pub(crate) fn enter_owned_screen<B: Backend<Error = io::Error> + Write>(
        &mut self,
        tui: &mut Tui<B>,
    ) -> io::Result<()> {
        tui.enter_alt_screen(true)
    }

    /// `true` when the view (or the presentation toggle) took `key`.
    pub(super) fn handle_owned_key(&mut self, key: KeyEvent) -> bool {
        if key.kind == KeyEventKind::Release {
            return false;
        }
        let view = &mut self.transcript_view;
        let cells = &self.transcript_cells;
        if !self.chat_widget.no_modal_or_popup_active() {
            if !(is_copy_key(key) && view.owns_interaction_key(key)) {
                return false;
            }
        } else if !view.has_active_interaction() {
            if is_transcript_key(key) {
                view.set_presentation(!view.is_detailed(), self.render_mode);
                return true;
            }
            if view.is_detailed() && key.code == KeyCode::Esc && key.modifiers.is_empty() {
                view.set_presentation(false, self.render_mode);
                return true;
            }
            if key.code == KeyCode::Enter
                && key.modifiers == KeyModifiers::NONE
                && self.chat_widget.composer_is_empty()
                && view.can_return_to_latest()
            {
                view.jump_to_latest();
                return true;
            }
        }
        let Some(action) = view.handle_key(key, cells) else {
            return false;
        };
        self.apply_view_action(action);
        true
    }

    pub(super) fn draw_owned<B: Backend<Error = io::Error> + Write>(
        &mut self,
        tui: &mut Tui<B>,
    ) -> io::Result<()> {
        self.load_older_pages();
        self.sync_browsing_highlight();
        let size = tui.terminal.size()?;
        if self
            .copy_notice
            .as_ref()
            .is_some_and(|(_, until)| *until <= Instant::now())
        {
            self.copy_notice = None;
        }
        let notice = self.copy_notice.as_ref().map(|(notice, _)| notice.clone());
        let leader = self.chords.leader_pending();
        // The side pane slides to where it should be, a frame at a time.
        let (fraction, sliding) = self.workspace.motion.advance(
            self.workspace.side_pane_open(),
            Instant::now(),
            size.width >= crate::app::workspace::SPLIT_MIN_WIDTH,
        );
        if sliding {
            self.schedule_frame(Instant::now() + crate::app::workspace::SLIDE_FRAME);
        } else if !self.workspace.side_pane_open() {
            self.workspace.closing_pane = None;
        }
        let layout =
            self.workspace
                .pane_layout(Rect::new(0, 0, size.width, size.height), leader, fraction);
        let width = layout.focused.width;
        // Browsing's hints take the view's footer row when it has none.
        let browsing = self
            .backtrack
            .is_browsing()
            .then(|| super::backtrack::browsing_footer(width));
        let dragging = self.workspace.is_dragging();
        self.prepare_sidebar_frame();
        let watch_only = self.active_sidebar_agent().is_some();
        let second_focused = self.workspace.second_focused();
        let cells = &self.transcript_cells;
        let view = &mut self.transcript_view;
        let (scanning, measured_footer) = prepare_pane(view, cells, width, browsing.is_some());
        self.chat_widget.set_navigation_footer(
            view.footer(width.saturating_sub(crate::ui_consts::FOOTER_INDENT_COLS as u16))
                .map(|footer| footer.lines)
                .or_else(|| browsing.clone().map(|line| vec![line])),
        );
        // The picture a closed pane showed, drawn while it slides out.
        let mut closing_pane = self.workspace.closing_pane.take();
        let chat_widget = &mut self.chat_widget;
        let (sidebar, parked) = self.workspace.sidebar_and_parked();
        let mut passive = layout.passive.zip(parked);
        let passive_animating = passive.as_mut().is_some_and(|(area, parked)| {
            let view = &mut parked.transcript_view;
            view.sync_history_tail(&parked.transcript_cells);
            view.prepare_width(area.width);
            view.advance_search(&parked.transcript_cells)
                || (view.is_following() && parked.chat_widget.has_live_entries())
        });
        let mut footer_rows = 0;
        tui.draw(u16::MAX, |frame| {
            let buf = frame.buffer_mut();
            let painted = paint_pane(
                buf,
                layout.focused,
                PanePaint {
                    chat_widget,
                    cells,
                    view,
                    notice,
                    browsing,
                    watch_only: watch_only && second_focused,
                    bounded: layout.strip.is_some(),
                },
            );
            footer_rows = painted.footer_rows;
            if let Some((area, parked)) = passive {
                let transcript =
                    parked
                        .chat_widget
                        .paint_parked(area, buf, watch_only && !second_focused);
                parked
                    .transcript_view
                    .render(transcript, buf, &parked.transcript_cells);
                closing_pane = Some(crate::app::workspace::PaneSnapshot::take(area, buf));
            }
            if let Some(area) = layout.closing {
                if let Some(snapshot) = closing_pane.as_ref() {
                    snapshot.paint(area, buf);
                }
            }
            super::workspace::paint_chrome(buf, &layout, dragging);
            frame.sidebar_image = sidebar.paint(&layout, buf);
            let cursor = if sidebar.owns_input() {
                sidebar.document_cursor().map(|pos| (pos.x, pos.y))
            } else {
                painted.cursor
            };
            if let Some((x, y)) = cursor.filter(|_| layout.hud.is_none()) {
                frame.set_cursor_position((x, y));
            }
        })?;
        self.workspace.closing_pane = if sliding { closing_pane } else { None };
        if layout.panel.is_some() {
            self.refresh_visible_side_prompts();
        }
        let layout_focused_empty = layout.focused.is_empty();
        self.workspace.remember_layout(layout);
        let view = &mut self.transcript_view;
        let dragging = view.tick_selection(&self.transcript_cells);
        let animating = view.is_following() && self.chat_widget.has_live_entries();
        if !layout_focused_empty
            && !(watch_only && second_focused)
            && footer_rows != measured_footer
        {
            self.schedule_frame(Instant::now());
        }
        if scanning || dragging {
            self.schedule_frame(Instant::now() + VIEW_TICK);
        }
        if animating || passive_animating {
            self.schedule_frame(Instant::now() + LIVE_TICK);
        }
        if let Some((_, until)) = self.copy_notice {
            self.schedule_frame(until);
        }
        self.chat_widget.reap_failed_views();
        // A stream lays out what it has not committed at the width drawn.
        self.chat_widget.sync_stream_width();
        Ok(())
    }
}

/// One conversation's pane, as [`paint_pane`] draws it.
struct PanePaint<'a> {
    chat_widget: &'a mut ChatWidget,
    cells: &'a [Arc<dyn HistoryCell>],
    view: &'a mut TranscriptView,
    notice: Option<String>,
    browsing: Option<Line<'static>>,
    watch_only: bool,
    bounded: bool,
}

/// What a painted pane leaves: the composer's cursor, and the footer rows
/// it drew.
struct Painted {
    cursor: Option<(u16, u16)>,
    footer_rows: usize,
}

/// Syncs a pane's view with its cells at `width`: whether its search still
/// scans, and the footer rows it will need.
fn prepare_pane(
    view: &mut TranscriptView,
    cells: &[Arc<dyn HistoryCell>],
    width: u16,
    browsing: bool,
) -> (bool, usize) {
    view.sync_history_tail(cells);
    view.prepare_width(width);
    let scanning = view.advance_search(cells);
    let measured = view
        .footer(width.saturating_sub(crate::ui_consts::FOOTER_INDENT_COLS as u16))
        .map_or(usize::from(browsing), |footer| footer.lines.len());
    (scanning, measured)
}

/// A conversation in `area`: its transcript view and the chat with navigation
/// hints below its status line; the follow-latest control (or a copy's notice) in the
/// blank row above the composer.
fn paint_pane(buf: &mut Buffer, area: Rect, pane: PanePaint<'_>) -> Painted {
    let PanePaint {
        chat_widget,
        cells,
        view,
        notice,
        browsing,
        watch_only,
        bounded,
    } = pane;
    if area.is_empty() {
        return Painted {
            cursor: None,
            footer_rows: 0,
        };
    }
    if watch_only {
        return paint_agent_reader(area, buf, view, cells);
    }
    let width = area.width;
    let height_limit = if bounded {
        crate::ui_consts::pane_composer_height_limit(area.height)
    } else {
        area.height
    };
    let chat_height = chat_widget.desired_height(width).min(height_limit);

    let transcript = Rect {
        height: area.height - chat_height,
        ..area
    };
    view.render(transcript, buf, cells);
    chat_widget.set_navigation_footer(
        view.footer(width.saturating_sub(crate::ui_consts::FOOTER_INDENT_COLS as u16))
            .map(|footer| footer.lines)
            .or_else(|| browsing.clone().map(|line| vec![line])),
    );
    let chat_area = Rect::new(area.x, area.bottom() - chat_height, width, chat_height);
    chat_widget.render(chat_area, buf);
    chat_widget.render_welcome(
        Rect::new(
            area.x,
            area.y,
            width,
            transcript.height.saturating_add(1).min(area.height),
        ),
        buf,
        view.is_following() && !view.is_detailed() && !view.has_active_interaction(),
    );
    // The chat's first row is the blank above the composer.
    let gap = (chat_height > 1 && chat_widget.no_modal_or_popup_active())
        .then(|| Rect::new(area.x, chat_area.y, width, 1));
    // A copy's notice takes the row from the follow control while it lasts.
    view.render_follow_control(gap.filter(|_| notice.is_none()), buf);
    if let (Some(gap), Some(notice)) = (gap, notice) {
        Line::from(notice).dim().render(gap, buf);
    }
    let footer = view.footer(width.saturating_sub(crate::ui_consts::FOOTER_INDENT_COLS as u16));
    let footer_rows = footer
        .as_ref()
        .map_or(usize::from(browsing.is_some()), |footer| footer.lines.len());
    let mut cursor = chat_widget.cursor_pos(chat_area);
    if let Some(footer) = footer {
        if let Some(column) = footer.cursor_column {
            cursor = Some((
                area.x + column + crate::ui_consts::FOOTER_INDENT_COLS as u16,
                area.bottom().saturating_sub(footer_rows as u16),
            ));
        }
    }
    Painted {
        cursor,
        footer_rows,
    }
}

fn paint_agent_reader(
    area: Rect,
    buf: &mut Buffer,
    view: &mut TranscriptView,
    cells: &[Arc<dyn HistoryCell>],
) -> Painted {
    use crate::footer_hint::{shortcut, HintLine};
    use crate::keymap::{self, Action};
    use ratatui::widgets::Paragraph;

    let heading = Rect { height: 1, ..area };
    let mut heading_line = crate::key_hint::hint_line("esc back to agents");
    heading_line.spans.push(ratatui::text::Span::styled(
        " · Watch only",
        ratatui::style::Style::default().add_modifier(ratatui::style::Modifier::DIM),
    ));
    heading_line.render(heading, buf);
    let mut body = Rect {
        y: heading.bottom(),
        height: area.height - 1,
        ..area
    };
    let footer = view.footer(body.width);
    let cursor_column = footer.as_ref().and_then(|footer| footer.cursor_column);
    let lines = footer.map_or_else(
        || {
            let keys = keymap::current();
            let hints = [
                Some(shortcut("↑/↓", "read")),
                keys.primary_label(Action::FindTranscript)
                    .map(|key| shortcut(&key, "find")),
                keys.primary_label(Action::SelectTranscript)
                    .map(|key| shortcut(&key, "select")),
            ];
            vec![HintLine::new(hints.into_iter().flatten(), body.width).line]
        },
        |footer| footer.lines,
    );
    let height = (lines.len() as u16).min(body.height.saturating_sub(1));
    let footer_area = Rect {
        y: body.bottom() - height,
        height,
        ..body
    };
    body.height -= height;
    body.height -= u16::from(body.height > 1);
    view.render(body, buf, cells);
    Paragraph::new(lines).render(footer_area, buf);
    Painted {
        cursor: cursor_column
            .filter(|_| height > 0)
            .map(|col| (area.x + col, footer_area.y)),
        footer_rows: usize::from(height),
    }
}
