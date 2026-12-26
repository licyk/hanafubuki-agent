// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! The app's event loop: it takes input ahead of everything else, holds a
//! stream's rows in one merged update while more arrive, and draws when a
//! frame is due (`stream_merge`, `input_rx`).

use std::io::{self, Write};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{RecvTimeoutError, TryRecvError};
use std::time::{Duration, Instant};

use ratatui::backend::Backend;

use super::{App, InputReceiver, IDLE_WAIT};
use crate::app_event::AppEvent;
use crate::tui::{FrameRequester, Tui};

impl App {
    /// Runs until the person quits.
    pub(crate) fn run<B: Backend<Error = io::Error> + Write>(
        &mut self,
        tui: &mut Tui<B>,
        events: &InputReceiver,
        frames: Option<&FrameRequester>,
    ) -> io::Result<()> {
        'app: loop {
            self.consume_scheduled_frame(frames);
            if !self.wait_turn(tui, events) {
                break;
            }
            self.consume_scheduled_frame(frames);
            if self.next_frame.is_some_and(|at| at <= Instant::now()) {
                // A slow frame may have queued the rest of a paste. Process
                // those timestamps before consulting the wall clock.
                while self.chat_widget.buffering_paste() {
                    let Ok(event) = events.try_recv() else {
                        break;
                    };
                    if !self.handle_event(tui, event) {
                        break 'app;
                    }
                }
                self.chat_widget.tick_active_view();
                self.draw(tui)?;
            }
        }
        self.commit_anim_running.store(false, Ordering::Release);
        self.write_tail_at_exit(tui)
    }

    /// One turn of the loop: whatever the input queue holds, the stream rows
    /// queued with it, then the event the ordinary queue woke the loop for.
    /// `false` when the app should exit.
    fn wait_turn<B: Backend<Error = io::Error> + Write>(
        &mut self,
        tui: &mut Tui<B>,
        events: &InputReceiver,
    ) -> bool {
        loop {
            // Input first, whatever else is waiting: a key typed while the
            // Agent streams does not queue behind its rows.
            match events.try_recv() {
                Ok(AppEvent::StreamUpdate(update)) => {
                    self.incoming.push(update);
                    continue;
                }
                Ok(event) => {
                    self.flush_incoming(tui);
                    if !self.handle_event(tui, event) {
                        return false;
                    }
                    continue;
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => return false,
            }
            self.flush_incoming(tui);
            if self.next_frame.is_some_and(|at| at <= Instant::now()) {
                // A frame is due: the rows are applied and drawn now rather
                // than waiting for an event that may be a while.
                return true;
            }
            match events.recv_timeout(self.next_wait()) {
                Ok(AppEvent::StreamUpdate(update)) => self.incoming.push(update),
                Ok(event) => return self.handle_event(tui, event),
                Err(RecvTimeoutError::Timeout) => return true,
                Err(RecvTimeoutError::Disconnected) => return false,
            }
        }
    }

    /// The longest the loop may sleep without a frame due.
    fn next_wait(&self) -> Duration {
        self.next_frame
            .map(|at| at.saturating_duration_since(Instant::now()))
            .unwrap_or(IDLE_WAIT)
    }

    /// Applies the stream updates the loop took off the queue but held back,
    /// merged, to the conversation each belongs to: their rows were
    /// committed before whatever the loop handles next, and a stream of a
    /// conversation that is not the one in the app's fields belongs to its
    /// parked owner, not to what is focused.
    pub(super) fn flush_incoming<B: Backend<Error = io::Error> + Write>(
        &mut self,
        tui: &mut Tui<B>,
    ) {
        for update in self.incoming.take() {
            self.dispatch(tui, AppEvent::StreamUpdate(update));
        }
    }

    /// Takes the app's one pending frame deadline, which every widget's
    /// request set, and schedules the frame it asks for.
    pub(crate) fn consume_scheduled_frame(&mut self, frames: Option<&FrameRequester>) {
        let Some(frames) = frames else {
            return;
        };
        if let Some(at) = frames.take_pending() {
            self.schedule_frame(at);
        }
    }
}
