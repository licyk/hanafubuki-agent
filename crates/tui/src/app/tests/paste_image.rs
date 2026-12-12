//! Pasting an image end to end, in Scrollback and Fullscreen: a clipboard
//! (a stand-in for the system's, which tests cannot hold) with an image
//! gives the draft `[Image #1]`, the image reaches the model's request read
//! from its copy outside the workspace, local history can recall it, and the transcript names it. A clipboard with text pastes
//! the text; with nothing, or none to read, Ctrl+V says why; an empty
//! bracketed paste attaches an image and is otherwise quiet. An earlier
//! message edited comes back with its images.

use parking_lot::Mutex;
use std::io::Cursor;
use std::sync::Arc;
use std::time::Duration;

use hanafubuki_agent::test_support::assistant_events;
use ratatui::crossterm::event::{KeyCode, KeyModifiers};

use super::Harness;
use crate::app_event::AppEvent;
use crate::clipboard::paste::{ClipboardContent, ClipboardError};
use crate::transcript_mode::TranscriptMode;

fn pixels() -> ClipboardContent {
    ClipboardContent::Pixels(image::RgbaImage::from_pixel(
        3,
        2,
        image::Rgba([250, 10, 10, 255]),
    ))
}

impl Harness {
    fn copy(&mut self, content: Result<ClipboardContent, ClipboardError>) {
        let value = Mutex::new(Some(content));
        self.app.image_paste.read =
            Arc::new(move || value.lock().take().unwrap_or(Err(ClipboardError::Empty)));
    }

    fn paste_image(&mut self) {
        self.key_with(KeyCode::Char('v'), KeyModifiers::CONTROL);
        self.wait_for_paste();
    }

    fn wait_for_paste(&mut self) {
        self.pump_until("the clipboard to be read", |h| {
            !h.app.chat_widget.paste_pending()
        });
    }

    /// Enter after a pause, so the keys before it are not a paste.
    fn send_after_a_pause(&mut self) {
        self.key_at(
            KeyCode::Enter,
            KeyModifiers::NONE,
            std::time::Instant::now() + Duration::from_secs(1),
        );
    }

    fn request_body(&self, index: usize) -> String {
        String::from_utf8_lossy(&self.server.requests()[index].body).into_owned()
    }
}

/// The base64 of a request's PNG images.
fn png_data_urls(body: &str) -> usize {
    body.matches("data:image/png;base64,").count()
}

fn an_image_is_pasted_sent_and_recalled(mode: TranscriptMode) {
    let mut harness = Harness::start_with(vec![assistant_events("A red image.")], true, mode);
    harness.pump_until_screen_shows("fixture-model");
    harness.copy(Ok(pixels()));
    harness.paste_image();
    assert_eq!(harness.composer_text(), "[Image #1]");
    let copy_path = harness
        .app
        .image_paste
        .directory
        .lock()
        .path()
        .unwrap()
        .join("clipboard-1.png");
    assert!(copy_path.is_file());
    // Outside the workspace: the system's temporary directory.
    assert!(!copy_path.starts_with(harness.home.path()));
    harness.type_text(" what is this?");
    harness.pump_until_screen_shows("[Image #1] what is this?");
    harness.send_after_a_pause();

    harness.pump_until_screen_shows("A red image.");
    let body = harness.request_body(0);
    assert_eq!(png_data_urls(&body), 1, "{body}");
    assert!(body.contains("[Image #1] what is this?"), "{body}");
    let transcript = harness.transcript();
    assert!(
        transcript.contains("[Image #1: clipboard-1.png]"),
        "{transcript}"
    );
    harness.pump_until_turn_ends();
    assert!(copy_path.is_file());
    harness.key(KeyCode::Up);
    assert!(harness.composer_text().contains("[Image #1]"));
    drop(harness);
    assert!(!copy_path.exists());
}

#[test]
fn an_image_is_pasted_and_sent_in_scrollback() {
    an_image_is_pasted_sent_and_recalled(TranscriptMode::Terminal);
}

#[test]
fn an_image_is_pasted_and_sent_in_fullscreen() {
    an_image_is_pasted_sent_and_recalled(TranscriptMode::Owned);
}

fn each_clipboard_says_what_it_holds(mode: TranscriptMode) {
    let mut harness = Harness::start_with(Vec::new(), true, mode);
    harness.pump_until_screen_shows("fixture-model");

    harness.copy(Err(ClipboardError::Empty));
    harness.paste_image();
    harness.pump_until_screen_shows("There is no image on the clipboard.");

    harness.copy(Err(ClipboardError::Unavailable("no display".to_string())));
    harness.paste_image();
    harness.pump_until_screen_shows(
        "The clipboard cannot be read (no display); save the image to a file and paste its path",
    );

    // Text and no image: pasted, as the terminal's paste would.
    harness.copy(Ok(ClipboardContent::Text("words copied".to_string())));
    harness.paste_image();
    assert_eq!(harness.composer_text(), "words copied");

    // A draft that is a `!` command takes none.
    harness.app.chat_widget.set_composer_text("!ls".to_string());
    harness.copy(Ok(pixels()));
    harness.paste_image();
    harness.pump_until_screen_shows("A `!` command takes no images.");
    assert_eq!(harness.composer_text(), "!ls");
    assert!(harness.app.image_paste.directory.lock().path().is_none());
}

#[test]
fn each_clipboard_says_what_it_holds_in_scrollback() {
    each_clipboard_says_what_it_holds(TranscriptMode::Terminal);
}

#[test]
fn each_clipboard_says_what_it_holds_in_fullscreen() {
    each_clipboard_says_what_it_holds(TranscriptMode::Owned);
}

#[test]
fn an_empty_paste_attaches_the_clipboards_image_and_is_otherwise_quiet() {
    let mut harness = Harness::start(Vec::new());
    harness.pump_until_screen_shows("fixture-model");
    harness.copy(Err(ClipboardError::Unavailable("no display".to_string())));
    assert!(harness
        .app
        .handle_event(&mut harness.tui, AppEvent::Paste(String::new())));
    harness.wait_for_paste();
    harness.copy(Ok(ClipboardContent::Text("not pasted twice".to_string())));
    assert!(harness
        .app
        .handle_event(&mut harness.tui, AppEvent::Paste(String::new())));
    harness.wait_for_paste();
    harness.app.draw(&mut harness.tui).unwrap();
    assert!(!harness.screen().contains("clipboard cannot be read"));
    assert_eq!(harness.composer_text(), "");

    harness.copy(Ok(pixels()));
    assert!(harness
        .app
        .handle_event(&mut harness.tui, AppEvent::Paste(String::new())));
    harness.wait_for_paste();
    assert_eq!(harness.composer_text(), "[Image #1]");
}

#[test]
fn a_copied_image_file_is_attached_where_it_is_and_kept() {
    let mut harness = Harness::start(vec![assistant_events("A JPEG.")]);
    harness.pump_until_screen_shows("fixture-model");
    let file = harness.home.path().join("photo.jpg");
    let mut jpeg = Cursor::new(Vec::new());
    image::RgbImage::from_pixel(4, 4, image::Rgb([0, 128, 255]))
        .write_to(&mut jpeg, image::ImageFormat::Jpeg)
        .unwrap();
    std::fs::write(&file, jpeg.into_inner()).unwrap();
    harness.copy(Ok(ClipboardContent::ImageFile(file.clone())));
    harness.paste_image();
    assert_eq!(harness.composer_text(), "[Image #1]");
    harness.send_after_a_pause();
    harness.pump_until_screen_shows("A JPEG.");
    harness.pump_until_turn_ends();
    // The Agent sends what it normalised; the person's file stays.
    assert_eq!(png_data_urls(&harness.request_body(0)), 1);
    assert!(harness.transcript().contains("[Image #1: photo.jpg]"));
    assert!(file.is_file());
}

#[test]
fn an_edited_message_comes_back_with_its_images() {
    let mut harness = Harness::owned(vec![
        assistant_events("First answer."),
        assistant_events("Again."),
    ]);
    harness.pump_until_screen_shows("fixture-model");
    harness.copy(Ok(pixels()));
    harness.paste_image();
    harness.type_text(" first");
    harness.send_after_a_pause();
    harness.pump_until_screen_shows("First answer.");
    harness.pump_until_turn_ends();

    harness.key(KeyCode::Esc);
    harness.key(KeyCode::Esc);
    harness.key(KeyCode::Enter);
    let screen = harness.pump_until_screen_shows("the original is archived");
    assert!(!screen.contains("image(s)"), "{screen}");
    assert_eq!(harness.composer_text(), "[Image #1] first");

    assert!(screen.contains("[Image #1: clipboard-1.png]"), "{screen}");
    harness.key(KeyCode::Home);
    harness.key(KeyCode::Up);
    harness.pump_until_screen_shows("Image preview");
    harness.key(KeyCode::Delete);
    assert!(!harness.composer_text().contains("[Image"));
    harness.key(KeyCode::F(7));
    assert_eq!(harness.composer_text(), "[Image #1] first");
    harness.key(KeyCode::Down);

    // Sent again from the fork, it carries its image, now the fork's.
    harness.send_after_a_pause();
    harness.pump_until_screen_shows("Again.");
    assert_eq!(png_data_urls(&harness.request_body(1)), 1);
}

#[test]
fn a_steer_retains_its_image_for_local_recall() {
    let mut harness = Harness::start_timed(
        vec![
            (assistant_events("Working on it."), Duration::from_secs(2)),
            (assistant_events("Steered."), Duration::ZERO),
        ],
        true,
        TranscriptMode::Terminal,
    );
    harness.type_and_submit("Start.");
    harness.pump_until("the turn to run", |harness| {
        harness.app.chat_widget.is_task_running()
    });
    harness.copy(Ok(pixels()));
    harness.paste_image();
    harness.type_text(" also this");
    harness.send_after_a_pause();
    harness.pump_until_screen_shows("Messages to be submitted after next tool call");
    let copy_path = harness
        .app
        .image_paste
        .directory
        .lock()
        .path()
        .unwrap()
        .join("clipboard-1.png");
    assert!(copy_path.is_file());

    harness.pump_until_screen_shows("Steered.");
    let body = harness.request_body(1);
    assert_eq!(png_data_urls(&body), 1, "{body}");
    assert!(body.contains("[Image #1] also this"), "{body}");
    assert!(harness
        .transcript()
        .contains("› [Image #1] also this\n  [Image #1: clipboard-1.png]"));
    harness.pump_until_turn_ends();
    assert!(copy_path.is_file());
    harness.key(KeyCode::Up);
    assert!(harness.composer_text().contains("[Image #1]"));
    drop(harness);
    assert!(!copy_path.exists());
}

#[test]
fn a_resumed_session_shows_its_messages_images() {
    let mut harness = Harness::start(vec![assistant_events("Seen.")]);
    harness.pump_until_screen_shows("fixture-model");
    harness.copy(Ok(pixels()));
    harness.paste_image();
    harness.send_after_a_pause();
    harness.pump_until_screen_shows("Seen.");
    harness.pump_until_turn_ends();

    harness.type_and_submit("/new");
    harness.pump_until("no session", |harness| {
        harness.app.bridge.session_id().is_none()
    });
    harness.type_and_submit("/resume");
    harness.wait_for_picker();
    harness.key(KeyCode::Enter);
    harness.pump_until("the resumed transcript", |harness| {
        harness.transcript().contains("Seen.")
    });
    let transcript = harness.transcript();
    assert!(
        transcript.contains("› [Image #1]\n  [Image #1: clipboard-1.png]"),
        "{transcript}"
    );
}

#[test]
fn a_slow_clipboard_never_blocks_editing_and_requires_a_fresh_submit() {
    let mut h = Harness::owned(vec![assistant_events("Only once.")]);
    h.pump_until_screen_shows("fixture-model");
    let (started, seen) = std::sync::mpsc::channel();
    let (send, wait) = std::sync::mpsc::channel();
    let wait = Mutex::new(wait);
    h.app.image_paste.read = Arc::new(move || {
        let _ = started.send(());
        wait.lock()
            .recv_timeout(super::DEADLINE)
            .map_err(|_| ClipboardError::Empty)
    });
    h.app.handle_paste("first ".into());
    h.key_with(KeyCode::Char('v'), KeyModifiers::CONTROL);
    h.pump_until("a clipboard worker", |_| seen.try_recv().is_ok());
    h.key(KeyCode::Enter);
    h.key(KeyCode::Tab);
    h.app.handle_paste(" last".into());
    assert!(h.server.requests().is_empty());
    assert!(h.app.chat_widget.paste_pending());
    assert_eq!(h.composer_text(), "first  last");
    send.send(pixels()).unwrap();
    h.wait_for_paste();
    assert_eq!(h.composer_text(), "first [Image #1] last");
    h.app.handle_paste("!".into());
    assert_eq!(h.composer_text(), "first [Image #1] last!");
    h.send_after_a_pause();
    h.pump_until_transcript_shows("Only once.");
    h.pump_until_turn_ends();
    assert_eq!(h.server.requests().len(), 1);
    assert_eq!(png_data_urls(&h.request_body(0)), 1);
}

fn prepare_pointer(h: &mut Harness) {
    h.app.mouse_env.terminal = crate::terminal_detection::TerminalName::WindowsTerminal;
    h.app.mouse_env.ssh = false;
    h.app.mouse_env.wsl = false;
    let mut p = h.app.chat_widget.preferences().clone();
    p.right_click_paste = hanafubuki_agent_settings_types::AgentRightClickPaste::On;
    h.app.apply_mapped_preferences(p);
}

fn right_click(h: &mut Harness) {
    use ratatui::crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
    assert!(h.app.handle_event(
        &mut h.tui,
        AppEvent::Mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Right),
            row: 4,
            column: 5,
            modifiers: KeyModifiers::NONE
        })
    ));
}

#[test]
fn a_terminal_paste_supersedes_a_pending_right_click() {
    let mut h = Harness::owned(Vec::new());
    h.pump_until_screen_shows("fixture-model");
    prepare_pointer(&mut h);
    h.copy(Ok(ClipboardContent::Text("terminal supplied".into())));
    right_click(&mut h);
    assert!(h.app.chat_widget.paste_pending());
    h.app.handle_paste("terminal supplied".into());
    assert!(!h.app.chat_widget.paste_pending());
    h.wait_for_paste();
    assert_eq!(h.composer_text(), "terminal supplied");
}

#[test]
fn right_click_obeys_fullscreen_terminal_ownership_and_live_preferences() {
    use crate::terminal_detection::TerminalName;
    use hanafubuki_agent_settings_types::AgentRightClickPaste::{Auto, Off, On};
    let mut h = Harness::owned(Vec::new());
    h.pump_until_screen_shows("fixture-model");
    prepare_pointer(&mut h);
    h.app.mouse_env.terminal = TerminalName::VsCode;
    assert!(!h.app.mouse_env.paste(On));
    h.app.mouse_env.terminal = TerminalName::Unknown;
    h.app.mouse_env.wsl = true;
    assert!(!h.app.mouse_env.paste(Auto));
    h.app.mouse_env.ssh = true;
    assert!(!h.app.mouse_env.paste(On));
    h.app.mouse_env.ssh = false;
    h.copy(Ok(ClipboardContent::Text("pointer".into())));
    right_click(&mut h);
    h.wait_for_paste();
    assert_eq!(h.composer_text(), "pointer");
    let mut p = h.app.chat_widget.preferences().clone();
    p.right_click_paste = Off;
    h.app.apply_mapped_preferences(p);
    right_click(&mut h);
    assert!(!h.app.chat_widget.paste_pending());
    assert_eq!(h.composer_text(), "pointer");
    drop(h);
    let mut h = Harness::start(Vec::new());
    h.pump_until_screen_shows("fixture-model");
    prepare_pointer(&mut h);
    right_click(&mut h);
    assert!(!h.app.chat_widget.paste_pending());
}

#[test]
fn a_clipboard_image_requested_during_startup_stays_editable_until_confirmed() {
    let mut h = Harness::start(vec![assistant_events("Startup image.")]);
    h.copy(Ok(pixels()));
    let mut draft = crate::bottom_pane::StartupDraft::new(h.app.app_event_tx.clone());
    let now = std::time::Instant::now();
    draft.key(
        ratatui::crossterm::event::KeyEvent::new(KeyCode::Char('v'), KeyModifiers::CONTROL),
        true,
        now,
    );
    draft.key(KeyCode::Enter.into(), true, now);
    h.app.chat_widget.take_startup_draft(draft, true);
    h.wait_for_paste();
    assert_eq!(h.app.chat_widget.composer_text(), "[Image #1]");
    assert!(h.server.requests().is_empty());
    h.send_after_a_pause();
    h.pump_until_screen_shows("Startup image.");
    assert_eq!(png_data_urls(&h.request_body(0)), 1);
}

#[test]
fn an_image_without_inline_text_survives_submission_recall_and_fork() {
    use crate::user_message::{ImageSource, MessageImage, UserMessage};
    let mut h = Harness::owned(vec![
        assistant_events("No text."),
        assistant_events("Sent again."),
    ]);
    let path = h.home.path().join("first.png");
    image::RgbImage::from_pixel(3, 2, image::Rgb([250u8, 10, 10]))
        .save(&path)
        .unwrap();
    h.app.chat_widget.submit_user_message(UserMessage {
        images: vec![MessageImage {
            source: ImageSource::File(path),
            name: "first.png".into(),
        }],
        ..Default::default()
    });
    assert!(h.app.chat_widget.has_pending_input() || h.app.chat_widget.is_task_running());
    h.pump_until_screen_shows("No text.");
    h.pump_until_turn_ends();
    assert_eq!(png_data_urls(&h.request_body(0)), 1);
    h.key(KeyCode::Esc);
    h.key(KeyCode::Esc);
    h.key(KeyCode::Enter);
    h.pump_until_screen_shows("the original is archived");
    assert!(!h.app.chat_widget.composer_is_empty());
    h.send_after_a_pause();
    h.pump_until_screen_shows("Sent again.");
    assert_eq!(png_data_urls(&h.request_body(1)), 1);
    h.pump_until_turn_ends();
    h.key(KeyCode::Up);
    assert!(!h.app.chat_widget.composer_is_empty());
    assert!(h.composer_text().is_empty());
}
