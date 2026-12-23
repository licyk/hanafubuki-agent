//! The thread that reads the terminal's input into the app loop. It stops
//! for terminal probes and external programs. Only the latter discard
//! typeahead before starting the reader again.
//!
//! The same thread answers cursor-position queries: a resize asks for the
//! cursor with `CSI 6 n` and the report `ESC [ row ; col R` is read here,
//! before crossterm's parser, and sent to the app loop. Nothing on the app
//! loop's thread ever waits for a terminal reply.

#[cfg(unix)]
use std::os::fd::AsRawFd;
#[cfg(unix)]
use std::os::unix::io::FromRawFd;
#[cfg(unix)]
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use ratatui::crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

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

/// The cursor report `ESC [ row ; col R` in 1-based cells, as the terminal
/// answers a `CSI 6 n` query. Read from the terminal's bytes before
/// crossterm's parser, which drops terminal replies for other filters.
#[cfg(unix)]
pub(super) fn parse_cursor_report(bytes: &[u8]) -> Option<(u16, u16)> {
    let rest = bytes.strip_prefix(b"\x1b[")?;
    let rest = rest.strip_suffix(b"R")?;
    let mut parts = rest.split(|byte| *byte == b';');
    let rows = parts.next()?;
    let columns = parts.next()?;
    if parts.next().is_some() {
        return None;
    }
    let parse = |digits: &[u8]| -> Option<u16> {
        if digits.is_empty() {
            return None;
        }
        std::str::from_utf8(digits).ok()?.parse::<u16>().ok()
    };
    Some((
        parse(columns)?.checked_sub(1)?,
        parse(rows)?.checked_sub(1)?,
    ))
}

/// The bytes of a cursor report sitting in the terminal's input, read
/// without blocking. The duplicate of standard input stays blocking: a
/// `poll` says when something is ready and a read takes one byte that is
/// already there. `O_NONBLOCK` is never set on the shared open file
/// description, so crossterm's own reader never sees `EAGAIN` from it.
///
/// A byte read here that is not part of a cursor report was taken from
/// crossterm, so it is handed to the app loop as a key event instead of
/// being dropped.
#[cfg(unix)]
pub(super) struct ReplyPeek {
    file: std::fs::File,
    /// Bytes read while looking for a report that turned out not to be
    /// one, kept for the next read so a typed key is not lost.
    pending: Vec<u8>,
}

#[cfg(unix)]
impl ReplyPeek {
    /// A duplicate of standard input, so the peek shares its open file
    /// description with crossterm's reader.
    fn open() -> Option<Self> {
        Self::open_fd(libc::STDIN_FILENO)
    }

    pub(super) fn open_fd(fd: libc::c_int) -> Option<Self> {
        // SAFETY: `isatty` on a valid descriptor only reads it.
        if unsafe { libc::isatty(fd) } != 1 {
            return None;
        }
        // SAFETY: `dup` of a valid descriptor gives a new owned descriptor,
        // which `from_raw_fd` takes.
        let duplicated = unsafe { libc::dup(fd) };
        if duplicated < 0 {
            return None;
        }
        // SAFETY: as above.
        let file = unsafe { std::fs::File::from_raw_fd(duplicated) };
        Some(Self {
            file,
            pending: Vec::new(),
        })
    }

    /// Whether the terminal has bytes for this descriptor now.
    fn ready(&self) -> bool {
        let mut poller = libc::pollfd {
            fd: self.file.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: `poller` is a valid one-entry array for the descriptor.
        unsafe { libc::poll(&mut poller, 1, 0) > 0 && poller.revents & libc::POLLIN != 0 }
    }

    /// One byte from the terminal, only when it already has it.
    fn read_byte(&mut self) -> Option<u8> {
        if !self.ready() {
            return None;
        }
        use std::io::Read as _;
        let mut byte = [0u8; 1];
        match self.file.read(&mut byte) {
            Ok(1) => Some(byte[0]),
            _ => None,
        }
    }

    /// A whole cursor report that is ready; `None` when not enough bytes
    /// have arrived to tell, or `Other` when the bytes are not a report
    /// and should reach the app as keys.
    pub(super) fn ready_report(&mut self) -> Report {
        let mut bytes = std::mem::take(&mut self.pending);
        while bytes.len() < 16 {
            let Some(byte) = self.read_byte() else {
                break;
            };
            bytes.push(byte);
            if byte == b'R' {
                break;
            }
        }
        if bytes.is_empty() {
            return Report::None;
        }
        if let Some(report) = parse_cursor_report(&bytes) {
            return Report::Cursor(report);
        }
        // A prefix that can still become `ESC [ digits ; digits R` waits
        // for the bytes that may be in flight; anything else is an escape
        // sequence or key for the app.
        if is_cursor_report_prefix(&bytes) {
            self.pending = bytes;
            Report::None
        } else {
            self.pending.clear();
            self.pending.push(bytes[0]);
            Report::Other
        }
    }

    /// The next byte that was not part of a cursor report.
    pub(super) fn take_pending_byte(&mut self) -> Option<u8> {
        if self.pending.is_empty() {
            return None;
        }
        Some(self.pending.remove(0))
    }
}

/// Whether `bytes` is a prefix of a cursor report that may still be
/// completed by more bytes.
#[cfg(unix)]
pub(super) fn is_cursor_report_prefix(bytes: &[u8]) -> bool {
    // A lone Esc is the user's key, not the start of a report: the
    // terminal answers `CSI 6 n` with at least `ESC [ digits`.
    let Some(rest) = bytes.strip_prefix(b"\x1b[") else {
        return false;
    };
    let mut parts = rest.split(|byte| *byte == b';');
    let rows = parts.next().unwrap_or_default();
    let columns = parts.next();
    let digits = |digits: &[u8]| digits.iter().all(|byte| byte.is_ascii_digit());
    if !digits(rows) {
        return false;
    }
    match columns {
        None => true,
        Some(_) if parts.next().is_some() => false,
        Some(columns) => digits(columns),
    }
}

#[cfg(unix)]
pub(super) enum Report {
    Cursor((u16, u16)),
    None,
    Other,
}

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

/// One cursor report the reader saw and took out of the terminal's input,
/// to be sent on to the app loop.
struct Reader {
    app_event_tx: AppEventSender,
    /// The terminal's input stream, peeked for cursor reports before
    /// crossterm reads it.
    #[cfg(unix)]
    peek: Option<Arc<Mutex<Option<ReplyPeek>>>>,
}

impl Reader {
    fn send(&self, event: AppEvent) {
        self.app_event_tx.send(event);
    }

    /// Consumes a cursor report already sitting in stdin, before crossterm
    /// reads it. The report is a terminal reply, never typed text. Any
    /// byte that does not start one is handed on as a key so it is not
    /// lost.
    #[cfg(unix)]
    fn take_cursor_report(&self) -> bool {
        let Some(peek) = &self.peek else {
            return false;
        };
        let mut guard = peek.lock().unwrap_or_else(|error| error.into_inner());
        let Some(peek) = guard.as_mut() else {
            return false;
        };
        match peek.ready_report() {
            Report::Cursor((x, y)) => {
                self.send(AppEvent::CursorReported(x, y));
                true
            }
            Report::Other => {
                let Some(byte) = peek.take_pending_byte() else {
                    return false;
                };
                let code = if byte == 0x1b {
                    KeyCode::Esc
                } else {
                    KeyCode::Char(char::from(byte))
                };
                self.send(AppEvent::Key(
                    KeyEvent::new(code, KeyModifiers::NONE),
                    std::time::Instant::now(),
                ));
                true
            }
            Report::None => false,
        }
    }

    #[cfg(not(unix))]
    fn take_cursor_report(&self) -> bool {
        false
    }
}

pub(crate) struct InputReader {
    app_event_tx: AppEventSender,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    #[cfg(unix)]
    wake: Option<UnixStream>,
    #[cfg(unix)]
    peek: Option<Arc<Mutex<Option<ReplyPeek>>>>,
}

impl InputReader {
    pub(crate) fn start(app_event_tx: AppEventSender) -> std::io::Result<Self> {
        let mut reader = Self {
            app_event_tx,
            stop: Arc::new(AtomicBool::new(false)),
            thread: None,
            #[cfg(unix)]
            wake: None,
            #[cfg(unix)]
            peek: None,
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
        #[cfg(unix)]
        let peek = Arc::new(Mutex::new(ReplyPeek::open()));
        #[cfg(unix)]
        let thread_peek = peek.clone();
        let thread = std::thread::Builder::new()
            .name("tui-input".to_string())
            .spawn(move || {
                #[cfg(unix)]
                let poll = || wait_for_input(&listener);
                #[cfg(not(unix))]
                let poll = || event::poll(POLL_INTERVAL);
                read_input(
                    &Reader {
                        app_event_tx,
                        #[cfg(unix)]
                        peek: Some(thread_peek),
                    },
                    &stopping,
                    poll,
                );
            })?;
        #[cfg(unix)]
        {
            self.wake = Some(wake);
            self.peek = Some(peek);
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
        if reader.take_cursor_report() {
            continue;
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
