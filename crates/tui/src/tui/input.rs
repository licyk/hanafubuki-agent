//! The thread that reads the terminal's input into the app loop. It stops
//! for terminal probes and external programs. Only the latter discard
//! typeahead before starting the reader again.
//!
//! Cursor-position replies are left to crossterm's parser and its cursor
//! filter. Nothing on the app loop's thread ever waits for a terminal reply.

#[cfg(unix)]
use std::os::fd::AsRawFd;
#[cfg(unix)]
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;

use ratatui::crossterm::event::{self, Event, KeyEventKind};

use crate::app_event::{AppEvent, AppEventSender};

/// How long one wait for input lasts. Between waits the reader releases
/// crossterm's event reader, so a terminal query gets its answer, and sees
/// whether it should stop.
const POLL_INTERVAL: Duration = Duration::from_millis(50);

// The Unix tty event source skips even its decoded queue for a zero
// timeout. Use its smallest positive poll unit before the wakeable wait.
#[cfg(unix)]
const BUFFER_POLL: Duration = Duration::from_millis(1);
#[cfg(not(unix))]
const BUFFER_POLL: Duration = Duration::ZERO;

/// Drops what the terminal holds unread: keys typed before the reader
/// starts (or while another program had the terminal) and the answers to
/// queries nothing waits for any more.
pub(crate) fn discard_input() {
    while event::poll(BUFFER_POLL).unwrap_or(false) {
        if event::read().is_err() {
            break;
        }
    }
}

struct Reader {
    app_event_tx: AppEventSender,
}

impl Reader {
    fn send(&self, event: AppEvent) {
        self.app_event_tx.send(event);
    }
}

pub(crate) struct InputReader {
    app_event_tx: AppEventSender,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    #[cfg(unix)]
    wake: Option<UnixStream>,
}

impl InputReader {
    pub(crate) fn start(app_event_tx: AppEventSender) -> std::io::Result<Self> {
        let mut reader = Self {
            app_event_tx,
            stop: Arc::new(AtomicBool::new(false)),
            thread: None,
            #[cfg(unix)]
            wake: None,
        };
        reader.spawn()?;
        Ok(reader)
    }

    /// Returns once the thread no longer reads the terminal.
    pub(crate) fn pause(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        #[cfg(unix)]
        self.wake.take();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }

    /// Reads again, after dropping what the terminal holds: keys typed
    /// while another program had it were not meant for the interface.
    pub(crate) fn resume(&mut self) -> std::io::Result<()> {
        discard_input();
        self.spawn()
    }

    /// Continue after a startup query, preserving any input still queued
    /// by the terminal.
    pub(crate) fn spawn(&mut self) -> std::io::Result<()> {
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = stop.clone();
        let app_event_tx = self.app_event_tx.clone();
        #[cfg(unix)]
        let (wake, listener) = UnixStream::pair()?;
        let thread = std::thread::Builder::new()
            .name("tui-input".to_string())
            .spawn(move || {
                #[cfg(unix)]
                let poll = || wait_for_input(&listener);
                #[cfg(not(unix))]
                let poll = || event::poll(POLL_INTERVAL);
                read_input(&Reader { app_event_tx }, &stopping, poll);
            })?;
        #[cfg(unix)]
        {
            self.wake = Some(wake);
        }
        self.stop = stop;
        self.thread = Some(thread);
        Ok(())
    }
}

impl Drop for InputReader {
    fn drop(&mut self) {
        self.pause();
    }
}

/// A cursor or identity query needs stdin immediately. Dropping the other
/// end wakes the poll without injecting bytes into the person's input.
#[cfg(unix)]
fn wait_for_input(listener: &UnixStream) -> std::io::Result<bool> {
    // Crossterm may already have decoded several events in a single read.
    if event::poll(BUFFER_POLL)? {
        return Ok(true);
    }
    let mut fds = [libc::STDIN_FILENO, listener.as_raw_fd()].map(|fd| libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    });
    // SAFETY: both descriptors stay open and the array covers both pollfd entries.
    // Retain the resize poll interval for signals delivered to another thread.
    let result = unsafe { libc::poll(fds.as_mut_ptr(), 2, POLL_INTERVAL.as_millis() as i32) };
    if result < 0 {
        let error = std::io::Error::last_os_error();
        if error.kind() != std::io::ErrorKind::Interrupted {
            return Err(error);
        }
    }
    Ok(false)
}

fn read_input(reader: &Reader, stop: &AtomicBool, poll: impl Fn() -> std::io::Result<bool>) {
    while !stop.load(Ordering::Relaxed) {
        match poll() {
            Ok(true) => {}
            Ok(false) => continue,
            Err(_) => return,
        }
        let event = match event::read() {
            Ok(event) => event,
            Err(_) => return,
        };
        match event {
            Event::Key(key) if key.kind != KeyEventKind::Release => {
                reader.send(AppEvent::Key(key, std::time::Instant::now()))
            }
            Event::Paste(text) => reader.send(AppEvent::Paste(text)),
            Event::Mouse(mouse) => reader.send(AppEvent::Mouse(mouse)),
            Event::Resize(_, _) | Event::FocusGained => reader.send(AppEvent::Redraw),
            _ => {}
        }
    }
}
