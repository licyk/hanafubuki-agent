// Modified from OpenAI Codex rust-v0.93.0 (Apache-2.0).

//! The terminal: its modes, set on entry and restored on exit and on a
//! fatal panic; the inline viewport at the bottom of the screen, with the
//! transcript written into the scrollback above it; the alternate screen
//! the overlays take over; the scheduling of frames; and the terminal handed
//! to another program and taken back (`handoff`).
//!
//! Codex reads the terminal with crossterm's async event stream behind a
//! broker it can pause; here one thread reads it (`input`), stopped while
//! another program has the terminal, and the app loop is a plain receive
//! loop.

mod alternate_screen;
mod handoff;
mod hover;
mod input;

use std::io::{self, stdout, Result, Stdout, Write};
use std::panic;
use std::sync::Once;
use std::time::{Duration, Instant};

use crate::terminal_hyperlinks::HyperlinkLine;
use ratatui::backend::{Backend, CrosstermBackend};
use ratatui::crossterm::event::{
    DisableBracketedPaste, EnableBracketedPaste, PopKeyboardEnhancementFlags,
    PushKeyboardEnhancementFlags,
};
use ratatui::crossterm::terminal::{disable_raw_mode, enable_raw_mode};
use ratatui::crossterm::terminal::{BeginSynchronizedUpdate, EndSynchronizedUpdate};
use ratatui::crossterm::{execute, queue};
use ratatui::layout::{Offset, Position, Rect};

use crate::app_event::{AppEvent, AppEventSender};
use crate::custom_terminal;
use crate::custom_terminal::Terminal as CustomTerminal;
use alternate_screen::ALTERNATE_SCREEN;
pub(crate) use input::{discard_input, InputReader};

/// The terminal type the application draws on.
pub(crate) type Terminal = CustomTerminal<CrosstermBackend<Stdout>>;

fn set_modes() -> Result<()> {
    execute!(stdout(), EnableBracketedPaste)?;
    enable_raw_mode()?;
    // Modified keys (Shift+Enter for a newline) are only told apart with
    // the keyboard enhancement flags; terminals without them (legacy
    // Windows consoles) still work, without the distinction.
    let _ = execute!(
        stdout(),
        PushKeyboardEnhancementFlags(alternate_screen::enhancement_flags())
    );
    Ok(())
}

/// Restores the terminal's modes; the inverse of [`set_modes`].
pub(crate) fn restore() -> Result<()> {
    let _ = ALTERNATE_SCREEN.restore(&mut stdout());
    // Pop may fail on platforms that didn't support the push; ignore errors.
    let _ = execute!(stdout(), PopKeyboardEnhancementFlags);
    execute!(stdout(), DisableBracketedPaste)?;
    disable_raw_mode()?;
    let _ = execute!(stdout(), ratatui::crossterm::cursor::Show);
    Ok(())
}

/// Restores the terminal however the screen that set it up returns.
pub(crate) struct RestoreOnDrop;

impl Drop for RestoreOnDrop {
    fn drop(&mut self) {
        let _ = restore();
    }
}

/// Install the restoration guard before any probe or viewport operation.
pub(crate) fn init() -> Result<RestoreOnDrop> {
    set_panic_hook();
    let restore = RestoreOnDrop;
    set_modes()?;
    Ok(restore)
}

pub(crate) fn terminal(owned: bool) -> Result<Terminal> {
    let backend = CrosstermBackend::new(stdout());
    if owned {
        CustomTerminal::fullscreen(backend)
    } else {
        CustomTerminal::inline(backend)
    }
}

/// Restores the terminal on a panic that ends the process, before the
/// previous hook reports it (the Agent's aborts, so nothing unwinds to a
/// guard that could restore it later). A contained panic, on an Agent
/// thread the Agent recovers from, leaves the interface running.
fn set_panic_hook() {
    static INSTALLED: Once = Once::new();
    INSTALLED.call_once(|| {
        let hook = panic::take_hook();
        panic::set_hook(Box::new(move |panic_info| {
            if !hanafubuki_agent_foundation::panic::is_panic_contained() {
                let _ = restore();
            }
            hook(panic_info);
        }));
    });
}

/// The terminal with its inline viewport and the transcript lines waiting
/// to be written above it. Tests draw it on a vt100 screen.
pub(crate) struct Tui<B: Backend<Error = io::Error> + Write = CrosstermBackend<Stdout>> {
    pub(crate) terminal: CustomTerminal<B>,
    hover: hover::Hover,
    pending_history_lines: Vec<HyperlinkLine>,
    /// Every line written into the scrollback since it was last cleared.
    #[cfg(test)]
    pub(crate) written_history_lines: Vec<HyperlinkLine>,
    /// The inline viewport, kept while an overlay holds the alternate screen.
    alt_saved_viewport: Option<Rect>,
    /// Scrollback's tail has the mouse (off the alternate screen).
    inline_mouse_capture: bool,
    /// The entered alternate screen reports the pointer.
    alt_mouse_capture: bool,
    /// The real terminal's input; tests have none, and then the terminal's
    /// raw mode is left alone too.
    input: Option<InputReader>,
    /// The terminal's answer to the cursor query sent for the current
    /// resize, once it arrived.
    resize_cursor_report: Option<Position>,
    /// A cursor query for the current resize is in flight; one at a time.
    resize_cursor_query_pending: bool,
    /// The screen size the query was sent for; the report is dropped once
    /// the process handles a different size.
    resize_cursor_queried_for: Option<ratatui::layout::Size>,
}

impl<B: Backend<Error = io::Error> + Write> Tui<B> {
    pub(crate) fn new(terminal: CustomTerminal<B>) -> Self {
        Self {
            terminal,
            hover: Default::default(),
            pending_history_lines: Vec::new(),
            #[cfg(test)]
            written_history_lines: Vec::new(),
            alt_saved_viewport: None,
            inline_mouse_capture: false,
            alt_mouse_capture: false,
            input: None,
            resize_cursor_report: None,
            resize_cursor_query_pending: false,
            resize_cursor_queried_for: None,
        }
    }

    #[cfg(test)]
    pub(crate) fn request_cursor_for_test(&mut self, size: ratatui::layout::Size) {
        self.resize_cursor_query_pending = true;
        self.resize_cursor_queried_for = Some(size);
    }

    /// Records the terminal's answer to the cursor query the resize sent.
    pub(crate) fn cursor_reported(&mut self, x: u16, y: u16) {
        self.resize_cursor_report = Some(Position { x, y });
        self.resize_cursor_query_pending = false;
    }

    /// Reads the terminal's input with `input` until [`Self::stop_input`].
    pub(crate) fn set_input(&mut self, input: InputReader) {
        self.input = Some(input);
    }

    pub(crate) fn stop_input(&mut self) {
        self.input = None;
    }

    /// Enters the alternate screen and expands the viewport to all of it,
    /// keeping the inline viewport for the return. With `capture_mouse`
    /// the pointer is reported to the app (a transcript view); without it
    /// the terminal turns the wheel into arrow keys.
    pub(crate) fn enter_alt_screen(&mut self, capture_mouse: bool) -> Result<()> {
        // The alternate screen sets the mouse its own way, and leaving it
        // turns it off.
        self.hover = Default::default();
        self.inline_mouse_capture = false;
        self.alt_mouse_capture = capture_mouse;
        self.terminal.set_insert_cursor(false)?;
        let entered = ALTERNATE_SCREEN.enter(self.terminal.backend_mut(), capture_mouse);
        if let Ok(size) = self.terminal.size() {
            self.alt_saved_viewport = Some(self.terminal.viewport_area);
            self.terminal
                .set_viewport_area(Rect::new(0, 0, size.width, size.height));
            let _ = self.terminal.clear();
        }
        entered
    }

    /// Leaves the alternate screen and restores the inline viewport.
    pub(crate) fn leave_alt_screen(&mut self) -> Result<()> {
        self.hover = Default::default();
        self.terminal.clear_sidebar_image()?;
        self.terminal.set_insert_cursor(false)?;
        let left = ALTERNATE_SCREEN.leave(self.terminal.backend_mut());
        if let Some(saved) = self.alt_saved_viewport.take() {
            self.terminal.set_viewport_area(saved);
        }
        left
    }

    /// Turns the pointer reporting of the entered alternate screen on or
    /// off.
    pub(crate) fn set_mouse_capture(&mut self, capture: bool) -> Result<()> {
        if self.alt_saved_viewport.is_some() {
            if !capture {
                self.hover = Default::default();
            }
            self.alt_mouse_capture = capture;
        }
        if !ALTERNATE_SCREEN.is_active() || ALTERNATE_SCREEN.is_capturing_mouse() == capture {
            return Ok(());
        }
        ALTERNATE_SCREEN.configure_input(self.terminal.backend_mut(), capture)
    }

    /// Takes the mouse for Scrollback's tail, or gives it back to the
    /// terminal; nothing while the alternate screen is entered.
    pub(crate) fn set_inline_mouse_capture(&mut self, capture: bool) -> Result<()> {
        if self.alt_saved_viewport.is_some() || self.inline_mouse_capture == capture {
            return Ok(());
        }
        if !capture {
            self.hover = Default::default();
        }
        self.inline_mouse_capture = capture;
        let backend = self.terminal.backend_mut();
        if capture {
            ALTERNATE_SCREEN.capture_pointer(backend)
        } else {
            ALTERNATE_SCREEN.disable_mouse(backend)
        }
    }

    #[cfg(test)]
    pub(crate) fn captures_inline_mouse(&self) -> bool {
        self.inline_mouse_capture
    }

    pub(crate) fn insert_history_lines(
        &mut self,
        lines: impl IntoIterator<Item = impl Into<HyperlinkLine>>,
    ) {
        self.pending_history_lines
            .extend(lines.into_iter().map(Into::into));
    }

    /// Draws the viewport at `height` rows, after writing the pending
    /// transcript lines into the scrollback above it.
    pub(crate) fn draw(
        &mut self,
        height: u16,
        draw_fn: impl FnOnce(&mut custom_terminal::Frame),
    ) -> Result<()> {
        // A cursor-position query cannot run inside the synchronized
        // update, so the viewport's move after a resize is found first. The
        // alternate screen's viewport is the whole screen at any size.
        let screen_size = self
            .terminal
            .size()
            .unwrap_or(self.terminal.last_known_screen_size);
        let resized = screen_size != self.terminal.last_known_screen_size;
        let mut pending_viewport_area = if self.alt_saved_viewport.is_some() {
            None
        } else {
            self.pending_viewport_area(self.resize_cursor_report)?
        };
        if resized && pending_viewport_area.is_none() {
            // Ask for the cursor only when the answer is needed; the reply
            // arrives as an event, never as a wait here. Tests have no
            // input thread to answer, so nothing is written there.
            if self.input.is_some() {
                self.request_cursor_position(screen_size)?;
            }
        }

        queue!(self.terminal.backend_mut(), BeginSynchronizedUpdate)?;
        let drawn = (|| {
            let terminal = &mut self.terminal;
            if let Some(new_area) = pending_viewport_area.take() {
                terminal.set_viewport_area(new_area);
                terminal.clear()?;
            }

            let size = terminal.size().unwrap_or(terminal.last_known_screen_size);

            let mut area = terminal.viewport_area;
            area.height = height.min(size.height);
            area.width = size.width;
            // If the viewport has expanded, scroll everything else up to make room.
            if area.bottom() > size.height {
                terminal
                    .backend_mut()
                    .scroll_region_up(0..area.top(), area.bottom() - size.height)?;
                area.y = size.height - area.height;
            }
            if area != terminal.viewport_area {
                // An expanded inline view can cover previously printed scrollback.
                // Clear from the upper of the two origins before painting it.
                if area.y < terminal.viewport_area.y {
                    terminal.set_viewport_area(area);
                    terminal.clear()?;
                } else {
                    terminal.clear()?;
                    terminal.set_viewport_area(area);
                }
            }

            if !self.pending_history_lines.is_empty() {
                #[cfg(test)]
                self.written_history_lines
                    .extend(self.pending_history_lines.iter().cloned());
                crate::insert_history::insert_history_lines(
                    terminal,
                    std::mem::take(&mut self.pending_history_lines),
                )?;
            }

            terminal.draw(|frame| {
                std::mem::swap(&mut frame.hover_targets, &mut self.hover.targets);
                frame.hover_targets.clear();
                draw_fn(frame);
                std::mem::swap(&mut frame.hover_targets, &mut self.hover.targets);
                self.hover.suppress_links = frame.suppress_link_hover;
                self.hover.paint(frame.buffer_mut());
            })
        })();
        execute!(self.terminal.backend_mut(), EndSynchronizedUpdate)?;
        drawn
    }

    /// Writes the cursor-position query without waiting for the reply. The
    /// input reader sees `ESC[row;colR` and reports it as an event.
    fn request_cursor_position(&mut self, size: ratatui::layout::Size) -> Result<()> {
        if self.resize_cursor_query_pending {
            return Ok(());
        }
        self.resize_cursor_query_pending = true;
        self.resize_cursor_queried_for = Some(size);
        // CSI 6 n: report the cursor position. Written directly: crossterm
        // only exposes the blocking `cursor::position()`.
        let backend = self.terminal.backend_mut();
        backend.write_all(b"\x1b[6n")?;
        Backend::flush(backend)
    }

    /// After a resize that moved the cursor, the viewport moves with it,
    /// so it stays at the same place relative to the transcript (a
    /// heuristic that works at least in iTerm2). The move is taken from the
    /// cursor report the reader thread delivers, never from a query this
    /// loop would block on.
    fn pending_viewport_area(&mut self, pending: Option<Position>) -> Result<Option<Rect>> {
        let terminal = &mut self.terminal;
        let screen_size = terminal.size().unwrap_or(terminal.last_known_screen_size);
        // A report for another size is stale once the screen changed again.
        if self
            .resize_cursor_queried_for
            .is_some_and(|size| size != screen_size)
        {
            self.resize_cursor_report = None;
            self.resize_cursor_query_pending = false;
            self.resize_cursor_queried_for = None;
        }
        // The frame that sent the query also resized its buffers, so the
        // report may arrive after last_known_screen_size already matches;
        // it is still the answer to a resize, and used for it.
        let queried = self.resize_cursor_queried_for == Some(screen_size);
        if !queried && screen_size == terminal.last_known_screen_size {
            return Ok(None);
        }
        let Some(cursor_pos) = pending else {
            return Ok(None);
        };
        self.resize_cursor_report = None;
        self.resize_cursor_query_pending = false;
        self.resize_cursor_queried_for = None;
        let last_known_cursor_pos = terminal.last_known_cursor_pos;
        if cursor_pos.y == last_known_cursor_pos.y {
            return Ok(None);
        }
        let offset = Offset {
            x: 0,
            y: cursor_pos.y as i32 - last_known_cursor_pos.y as i32,
        };
        Ok(Some(terminal.viewport_area.offset(offset)))
    }

    /// Clears the terminal's scrollback and screen (`/clear`), with the
    /// lines not written yet; the inline viewport starts again at the top.
    /// One sequence: some terminals (Terminal.app, Warp) keep the
    /// scrollback when the purge and the clear come separately.
    pub(crate) fn clear_scrollback(&mut self) -> Result<()> {
        self.pending_history_lines.clear();
        #[cfg(test)]
        self.written_history_lines.clear();
        let backend = self.terminal.backend_mut();
        backend.write_all(b"\x1b[r\x1b[0m\x1b[H\x1b[2J\x1b[3J\x1b[H")?;
        Write::flush(backend)?;
        // The cursor is home: a resize's move of the viewport is measured
        // from there.
        self.terminal.last_known_cursor_pos = ratatui::layout::Position::new(0, 0);
        let mut area = self.terminal.viewport_area;
        area.y = 0;
        self.terminal.set_viewport_area(area);
        self.terminal.clear()
    }

    /// Clears the viewport, so what the shell prints next follows the
    /// transcript.
    pub(crate) fn leave(&mut self) -> Result<()> {
        self.terminal.clear()
    }
}

/// A handle the widgets hold to have a frame drawn, now or later.
#[derive(Clone, Debug)]
pub(crate) struct FrameRequester {
    app_event_tx: AppEventSender,
}

impl FrameRequester {
    pub(crate) fn new(app_event_tx: AppEventSender) -> Self {
        Self { app_event_tx }
    }

    pub(crate) fn schedule_frame(&self) {
        self.app_event_tx
            .send(AppEvent::ScheduleFrame(Instant::now()));
    }

    pub(crate) fn schedule_frame_in(&self, dur: Duration) {
        self.app_event_tx
            .send(AppEvent::ScheduleFrame(Instant::now() + dur));
    }

    #[cfg(test)]
    pub(crate) fn test_dummy() -> Self {
        let (tx, _rx) = std::sync::mpsc::channel();
        Self::new(AppEventSender::new(tx))
    }
}

#[cfg(test)]
mod tests;
