// Modified from OpenAI Codex cf3ff1530d82 (Apache-2.0).

//! The terminal's device attributes, asked of the terminal itself: the
//! primary (`CSI ? c`) and secondary (`CSI > c`) replies a terminal sends
//! when queried, which over SSH are the only word on which terminal is at
//! the other end. Terminal.app's pair is recognized; everything else is not
//! it, and an incomplete or missing reply is unknown.

use std::fs::File;
use std::fs::OpenOptions;
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::io::FromRawFd;
use std::time::{Duration, Instant};

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::app_event::{AppEvent, AppEventSender};

/// How long the terminal has to answer; one that does not is left unknown.
const TIMEOUT: Duration = Duration::from_millis(250);

/// The query: the primary device attributes, then the secondary, so one
/// reply that comes back for the other is not mistaken for both.
const QUERY: &[u8] = b"\x1b[?c\x1b[>c";

/// Asks the terminal for its device attributes and returns what it said
/// until both replies are in or the wait is over; `None` when there is no
/// terminal to ask.
pub(super) fn probe(sender: &AppEventSender) -> Option<bool> {
    let read = Reader::open()?;
    // Asked on the controlling terminal where there is one, as crossterm
    // asks its own queries; otherwise on standard output, which the
    // interface requires to be the terminal too.
    if let Ok(mut tty) = OpenOptions::new().write(true).open("/dev/tty") {
        tty.write_all(QUERY).ok()?;
        tty.flush().ok()?;
    } else {
        let mut stdout = io::stdout().lock();
        stdout.write_all(QUERY).ok()?;
        stdout.flush().ok()?;
    }
    let reply = read.reply();
    forward_input(&reply, sender);
    is_apple_terminal(&reply)
}

/// The stream the terminal's reply comes on, nonblocking while it is read.
///
/// A duplicate of standard input, the stream the input thread reads later
/// and the one the terminal answers on. The duplicate shares the open file
/// description with it, so `O_NONBLOCK` is a change to both; it is made for
/// the probe and undone when the reader is dropped. Without a terminal on
/// standard input (embedded, redirected) the controlling terminal stands in.
struct Reader {
    file: File,
    original_flags: libc::c_int,
}

impl Reader {
    fn open() -> Option<Self> {
        // SAFETY: `dup` of a valid descriptor gives a new owned descriptor,
        // which `from_raw_fd` takes; a failure is reported, not a descriptor.
        let duplicated = unsafe { libc::dup(libc::STDIN_FILENO) };
        let file = if duplicated < 0 {
            OpenOptions::new().read(true).open("/dev/tty").ok()?
        } else {
            // SAFETY: as above.
            unsafe { File::from_raw_fd(duplicated) }
        };
        // SAFETY: `fcntl` on an open descriptor `file` owns; the flags are
        // read first, and put back on drop.
        let original_flags = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETFL) };
        if original_flags < 0
            || unsafe {
                libc::fcntl(
                    file.as_raw_fd(),
                    libc::F_SETFL,
                    original_flags | libc::O_NONBLOCK,
                )
            } < 0
        {
            return None;
        }
        Some(Self {
            file,
            original_flags,
        })
    }

    /// What the terminal answers within [`TIMEOUT`], stopping once both
    /// replies have arrived.
    fn reply(mut self) -> Vec<u8> {
        let deadline = Instant::now() + TIMEOUT;
        let mut reply = Vec::new();
        // Stop exactly at the second terminator. Reading ahead can leave the
        // start of a UTF-8 character or paste here and its end in crossterm.
        let mut byte = [0];
        let mut escape = false;
        while Instant::now() < deadline {
            match self.file.read(&mut byte) {
                Ok(0) => break,
                Ok(_) => {
                    reply.push(byte[0]);
                    match byte[0] {
                        0x1b => escape = true,
                        b'c' if std::mem::take(&mut escape)
                            && is_apple_terminal(&reply).is_some() =>
                        {
                            break
                        }
                        _ => {}
                    }
                }
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    if !self.readable(deadline) {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
        reply
    }

    /// Waits up to `deadline` for the reader to have something to read.
    fn readable(&self, deadline: Instant) -> bool {
        let mut poller = libc::pollfd {
            fd: self.file.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        let timeout = deadline
            .saturating_duration_since(Instant::now())
            .as_millis()
            .min(i32::MAX as u128) as i32;
        // SAFETY: `poller` is a valid `pollfd` for the open reader's descriptor,
        // and `poll` only reads it.
        let ready = unsafe { libc::poll(&mut poller, 1, timeout) };
        ready > 0 && poller.revents & libc::POLLIN != 0
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        // SAFETY: restoring on an open descriptor we own the flags read from
        // it in `open`.
        unsafe {
            libc::fcntl(self.file.as_raw_fd(), libc::F_SETFL, self.original_flags);
        }
    }
}

/// Whether Terminal.app's pair of replies is in `input`; `None` until both
/// a primary and a secondary reply are complete.
///
/// A pair inside a bracketed paste is what the person pasted, not what the
/// terminal said, so it is skipped; a `c` after another CSI reply is text
/// typed after it, not the reply's end.
pub(super) fn is_apple_terminal(input: &[u8]) -> Option<bool> {
    let mut primary = None;
    let mut secondary = None;
    for (prefix, payload, _) in attributes(input) {
        match prefix {
            b'?' => primary = Some(payload),
            b'>' => secondary = Some(payload),
            _ => {}
        }
    }
    let (primary, secondary) = (primary?, secondary?);
    Some(primary == b"1;2" && secondary == b"1;95;0")
}

fn attributes(input: &[u8]) -> impl Iterator<Item = (u8, &[u8], std::ops::Range<usize>)> {
    let mut inside_paste = false;
    let mut offset = 0usize;
    input
        .split(|byte| *byte == b'\x1b')
        .enumerate()
        .filter_map(move |(index, sequence)| {
            let start = offset.saturating_sub(1);
            offset += sequence.len() + 1;
            if index == 0 {
                return None;
            }
            match sequence {
                [b'[', b'2', b'0', b'0', b'~', ..] => inside_paste = true,
                [b'[', b'2', b'0', b'1', b'~', ..] => inside_paste = false,
                [b'[', prefix @ (b'?' | b'>'), payload @ ..] if !inside_paste => {
                    let end = payload
                        .iter()
                        .position(|byte| (0x40..=0x7e).contains(byte))?;
                    if payload[end] == b'c' {
                        return Some((*prefix, &payload[..end], start..start + 4 + end));
                    }
                }
                _ => {}
            }
            None
        })
}

fn forward_input(input: &[u8], sender: &AppEventSender) {
    let mut parser = termina::Parser::default();
    let mut start = 0;
    for (_, _, range) in attributes(input) {
        parser.parse(&input[start..range.start], true);
        start = range.end;
    }
    parser.parse(&input[start..], false);
    while let Some(event) = parser.pop() {
        match event {
            termina::Event::Key(key) if key.kind != termina::event::KeyEventKind::Release => {
                if let Some(code) = key_code(key.code) {
                    sender.send(AppEvent::Key(
                        KeyEvent::new(code, modifiers(key.modifiers)),
                        std::time::Instant::now(),
                    ));
                }
            }
            termina::Event::Paste(text) => sender.send(AppEvent::Paste(text)),
            _ => {}
        }
    }
}

fn modifiers(input: termina::event::Modifiers) -> KeyModifiers {
    use termina::event::Modifiers;
    let mut result = KeyModifiers::empty();
    for (source, target) in [
        (Modifiers::SHIFT, KeyModifiers::SHIFT),
        (Modifiers::CONTROL, KeyModifiers::CONTROL),
        (Modifiers::ALT, KeyModifiers::ALT),
        (Modifiers::SUPER, KeyModifiers::SUPER),
        (Modifiers::HYPER, KeyModifiers::HYPER),
        (Modifiers::META, KeyModifiers::META),
    ] {
        result.set(target, input.contains(source));
    }
    result
}

fn key_code(code: termina::event::KeyCode) -> Option<KeyCode> {
    use termina::event::KeyCode as Key;
    Some(match code {
        Key::Char(c) => KeyCode::Char(c),
        Key::Enter => KeyCode::Enter,
        Key::Backspace => KeyCode::Backspace,
        Key::Tab => KeyCode::Tab,
        Key::Escape => KeyCode::Esc,
        Key::Left => KeyCode::Left,
        Key::Right => KeyCode::Right,
        Key::Up => KeyCode::Up,
        Key::Down => KeyCode::Down,
        Key::Home => KeyCode::Home,
        Key::End => KeyCode::End,
        Key::BackTab => KeyCode::BackTab,
        Key::PageUp => KeyCode::PageUp,
        Key::PageDown => KeyCode::PageDown,
        Key::Insert => KeyCode::Insert,
        Key::Delete => KeyCode::Delete,
        Key::KeypadBegin => KeyCode::KeypadBegin,
        Key::CapsLock => KeyCode::CapsLock,
        Key::ScrollLock => KeyCode::ScrollLock,
        Key::NumLock => KeyCode::NumLock,
        Key::PrintScreen => KeyCode::PrintScreen,
        Key::Pause => KeyCode::Pause,
        Key::Menu => KeyCode::Menu,
        Key::Null => KeyCode::Null,
        Key::Function(n) => KeyCode::F(n),
        Key::Modifier(_) | Key::Media(_) => return None,
    })
}

#[cfg(test)]
mod tests;
