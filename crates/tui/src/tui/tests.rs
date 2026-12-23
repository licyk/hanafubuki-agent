//! The inline viewport on an emulated terminal: growing it scrolls the
//! transcript up (ratatui's scrolling regions, upstream), and history is
//! written above it.

use ratatui::layout::Rect;
use ratatui::text::Line;
use ratatui::widgets::{Paragraph, Widget};

use super::Tui;
use crate::custom_terminal::Terminal;
use crate::test_support::VT100Backend;

fn rows(tui: &Tui<VT100Backend>) -> Vec<String> {
    let screen = tui.terminal.backend().vt100().screen();
    let (height, width) = screen.size();
    (0..height)
        .map(|row| {
            screen
                .contents_between(row, 0, row, width)
                .trim_end()
                .to_string()
        })
        .collect()
}

#[test]
fn a_growing_viewport_scrolls_the_transcript_up_and_history_goes_above_it() {
    let mut terminal = Terminal::with_options(VT100Backend::new(20, 8)).unwrap();
    terminal.set_viewport_area(Rect::new(0, 7, 20, 1));
    let mut tui = Tui::new(terminal);
    tui.insert_history_lines(vec![Line::from("first"), Line::from("second")]);
    tui.draw(1, |frame| {
        let area = frame.area();
        Paragraph::new("composer").render(area, frame.buffer_mut());
    })
    .unwrap();
    assert_eq!(rows(&tui)[5..], ["first", "second", "composer"]);

    tui.draw(3, |frame| {
        let area = frame.area();
        Paragraph::new(vec![Line::from("a"), Line::from("b"), Line::from("c")])
            .render(area, frame.buffer_mut());
    })
    .unwrap();
    assert_eq!(rows(&tui)[3..], ["first", "second", "a", "b", "c"]);
    assert_eq!(tui.terminal.viewport_area, Rect::new(0, 5, 20, 3));
}

#[test]
fn a_cursor_report_is_read_as_a_zero_based_cell() {
    assert_eq!(
        super::input::parse_cursor_report(b"\x1b[20;10R"),
        Some((9, 19))
    );
    assert_eq!(
        super::input::parse_cursor_report(b"\x1b[1;1R"),
        Some((0, 0))
    );
    assert_eq!(super::input::parse_cursor_report(b"\x1b[abcR"), None);
    assert_eq!(super::input::parse_cursor_report(b"\x1b[2R"), None);
    assert_eq!(super::input::parse_cursor_report(b"\x1b[1;2;3R"), None);
}

#[test]
fn a_cursor_report_prefix_is_told_from_other_escape_sequences() {
    use super::input::is_cursor_report_prefix;
    assert!(!is_cursor_report_prefix(b"\x1b"));
    assert!(is_cursor_report_prefix(b"\x1b["));
    assert!(is_cursor_report_prefix(b"\x1b[12;3"));
    assert!(!is_cursor_report_prefix(b"\x1b[A"));
    assert!(!is_cursor_report_prefix(b"\x1b[12;3;4"));
}

/// A resize whose cursor report names a row above the last known one moves
/// the inline viewport, as iTerm2 reports after a window resize.
#[test]
fn a_cursor_report_after_a_resize_moves_the_inline_viewport() {
    let mut terminal = Terminal::with_options(VT100Backend::new(20, 8)).unwrap();
    terminal.set_viewport_area(Rect::new(0, 7, 20, 1));
    let mut tui = Tui::new(terminal);
    tui.terminal.backend_mut().resize(20, 6);
    tui.cursor_reported(0, 3);
    tui.draw(1, |frame| {
        let area = frame.area();
        Paragraph::new("composer").render(area, frame.buffer_mut());
    })
    .unwrap();
    // The cursor fell from row 7 (the last drawn row) to row 3: the
    // viewport keeps its place relative to the content, clamped to the
    // new screen (7 - 4 = 3, and 3 + 1 + ... stays on screen).
    assert_eq!(tui.terminal.viewport_area, Rect::new(0, 5, 20, 1));
    assert_eq!(rows(&tui).len(), 6);
}

/// A report that arrives after the frame that sent the query has resized
/// the buffers is still used: `last_known_screen_size` already matches the
/// terminal, but the query names this size.
#[test]
fn a_cursor_report_after_the_resize_frame_moves_the_viewport() {
    let mut terminal = Terminal::with_options(VT100Backend::new(20, 8)).unwrap();
    terminal.set_viewport_area(Rect::new(0, 7, 20, 1));
    terminal.last_known_cursor_pos = ratatui::layout::Position::new(0, 7);
    terminal.resize(ratatui::layout::Size::new(20, 6)).unwrap();
    let mut tui = Tui::new(terminal);
    tui.request_cursor_for_test(ratatui::layout::Size::new(20, 6));
    tui.cursor_reported(0, 3);
    tui.draw(1, |frame| {
        let area = frame.area();
        Paragraph::new("composer").render(area, frame.buffer_mut());
    })
    .unwrap();
    assert_eq!(tui.terminal.viewport_area, Rect::new(0, 3, 20, 1));
}

#[cfg(unix)]
#[test]
fn the_reply_peek_leaves_the_shared_terminal_flags_alone() {
    use super::input::ReplyPeek;

    let mut master = 0;
    let mut slave = 0;
    // SAFETY: `openpty` fills both descriptors; the caller owns them.
    let opened = unsafe {
        libc::openpty(
            &mut master,
            &mut slave,
            std::ptr::null_mut(),
            std::ptr::null(),
            std::ptr::null(),
        )
    };
    assert_eq!(opened, 0, "openpty");

    // SAFETY: `fcntl` reads the flags of an open descriptor.
    let before = unsafe { libc::fcntl(slave, libc::F_GETFL) };
    let peek = ReplyPeek::open_fd(slave);
    assert!(peek.is_some());
    // SAFETY: as above.
    let after = unsafe { libc::fcntl(slave, libc::F_GETFL) };
    assert_eq!(before, after);
    assert_eq!(
        after & libc::O_NONBLOCK,
        0,
        "peek left O_NONBLOCK on the tty"
    );

    drop(peek);
    // SAFETY: both descriptors are owned here and closed once.
    unsafe {
        libc::close(master);
        libc::close(slave);
    }
}

#[cfg(unix)]
#[test]
fn the_reply_peek_reads_a_report_without_blocking_the_terminal() {
    use super::input::{ReplyPeek, Report};
    use std::io::Write as _;
    use std::os::fd::FromRawFd as _;

    let mut master = 0;
    let mut slave = 0;
    // SAFETY: `openpty` fills both descriptors; the caller owns them.
    assert_eq!(
        unsafe {
            libc::openpty(
                &mut master,
                &mut slave,
                std::ptr::null_mut(),
                std::ptr::null(),
                std::ptr::null(),
            )
        },
        0
    );
    let mut termios = unsafe { std::mem::zeroed::<libc::termios>() };
    assert_eq!(unsafe { libc::tcgetattr(slave, &mut termios) }, 0);
    unsafe { libc::cfmakeraw(&mut termios) };
    assert_eq!(
        unsafe { libc::tcsetattr(slave, libc::TCSANOW, &termios) },
        0
    );
    // SAFETY: `master` is an open descriptor owned here; wrap it to write.
    let mut writer = unsafe { std::fs::File::from_raw_fd(master) };
    writer.write_all(b"\x1b[5;3R").unwrap();
    writer.flush().unwrap();

    let mut peek = ReplyPeek::open_fd(slave).unwrap();
    match peek.ready_report() {
        Report::Cursor((x, y)) => assert_eq!((x, y), (2, 4)),
        _ => panic!("expected a cursor report"),
    }
    // SAFETY: `slave` is owned here and closed once.
    unsafe { libc::close(slave) };
    drop(writer);
}

#[cfg(unix)]
#[test]
fn a_typed_key_is_not_eaten_by_the_reply_peek() {
    use super::input::{ReplyPeek, Report};
    use std::io::Write as _;
    use std::os::fd::FromRawFd as _;

    let mut master = 0;
    let mut slave = 0;
    // SAFETY: `openpty` fills both descriptors; the caller owns them.
    assert_eq!(
        unsafe {
            libc::openpty(
                &mut master,
                &mut slave,
                std::ptr::null_mut(),
                std::ptr::null(),
                std::ptr::null(),
            )
        },
        0
    );
    let mut termios = unsafe { std::mem::zeroed::<libc::termios>() };
    assert_eq!(unsafe { libc::tcgetattr(slave, &mut termios) }, 0);
    unsafe { libc::cfmakeraw(&mut termios) };
    assert_eq!(
        unsafe { libc::tcsetattr(slave, libc::TCSANOW, &termios) },
        0
    );
    // SAFETY: `master` is an open descriptor owned here; wrap it to write.
    let mut writer = unsafe { std::fs::File::from_raw_fd(master) };
    writer.write_all(b"a").unwrap();
    writer.flush().unwrap();

    let mut peek = ReplyPeek::open_fd(slave).unwrap();
    assert!(matches!(peek.ready_report(), Report::Other));
    assert_eq!(peek.take_pending_byte(), Some(b'a'));
    // SAFETY: `slave` is owned here and closed once.
    unsafe { libc::close(slave) };
    drop(writer);
}
