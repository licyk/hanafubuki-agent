// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

//! The draft's images (Codex's attachment, paste-path and
//! `apply_external_edit` image tests): placeholders, their deletion and
//! renumbering, pasted paths, the limits, and the draft's images through
//! submission, recall, Ctrl+R, a message put back and Ctrl+G.

use std::collections::BTreeMap;
use std::io::Cursor;
use std::path::Path;
use std::sync::mpsc::{channel, Receiver};

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::super::{ChatComposer, InputResult};
use crate::app_event::{AppEvent, AppEventSender};
use crate::keymap::{self, Keymap};
use crate::user_message::{ImageSource, MessageImage, UserMessage};

fn new_composer() -> (ChatComposer, Receiver<AppEvent>) {
    let (tx, rx) = channel();
    let composer = ChatComposer::new(true, AppEventSender::new(tx), false, String::new());
    (composer, rx)
}

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn ctrl(c: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL)
}

fn asked(events: &Receiver<AppEvent>) -> bool {
    events
        .try_iter()
        .any(|event| matches!(event, AppEvent::ReadPaste(_)))
}

fn resolve_paths(composer: &mut ChatComposer, events: &Receiver<AppEvent>) {
    let reader = crate::clipboard::reading::Reader::default();
    while let Ok(event) = events.try_recv() {
        if let AppEvent::ReadPaste(job) = event {
            job.slot.finish(reader.run(job.source));
        }
    }
    composer.finish_paste();
}

fn errors(events: &Receiver<AppEvent>) -> Vec<String> {
    events
        .try_iter()
        .filter_map(|event| match event {
            AppEvent::InsertHistoryCell(cell) => Some(
                cell.display_lines(200)
                    .iter()
                    .map(|line| line.to_string())
                    .collect::<String>(),
            ),
            _ => None,
        })
        .collect()
}

fn png() -> Vec<u8> {
    let mut bytes = Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(2, 2, image::Rgba([1, 2, 3, 255]))
        .write_to(&mut bytes, image::ImageFormat::Png)
        .unwrap();
    bytes.into_inner()
}

/// A clipboard image's copy at `directory/name`.
fn pasted(directory: &Path, name: &str) -> MessageImage {
    let path = directory.join(name);
    std::fs::write(&path, png()).unwrap();
    MessageImage {
        source: ImageSource::pasted(path),
        name: name.to_string(),
    }
}

fn names(images: &[MessageImage]) -> Vec<&str> {
    images.iter().map(|image| image.name.as_str()).collect()
}

fn submit(composer: &mut ChatComposer) -> UserMessage {
    match composer.handle_key_event(key(KeyCode::Enter)).0 {
        InputResult::Submitted(message) => message,
        other => panic!("not sent: {other:?}"),
    }
}

#[test]
fn ctrl_v_and_ctrl_alt_v_ask_for_the_clipboards_image() {
    let (mut composer, events) = new_composer();
    composer.set_text_content("a draft".to_string());
    composer.handle_key_event(ctrl('v'));
    assert!(asked(&events));
    assert_eq!(composer.textarea.text(), "a draft");

    // Ctrl+Alt+V too, but on Windows, where Ctrl+Alt is AltGr: there it is
    // the composer's to type, and asks for nothing.
    let (mut typed, typed_events) = new_composer();
    typed.handle_key_event(KeyEvent::new(
        KeyCode::Char('v'),
        KeyModifiers::CONTROL | KeyModifiers::ALT,
    ));
    assert_eq!(asked(&typed_events), cfg!(not(windows)));

    // Not with a popup or the history search open, nor without the keys.
    composer.set_text_content("/mo".to_string());
    composer.handle_key_event(ctrl('v'));
    assert!(!asked(&events));
    assert_eq!(composer.textarea.text(), "/mo");
    composer.set_text_content(String::new());
    composer.handle_key_event(ctrl('r'));
    composer.handle_key_event(ctrl('v'));
    assert!(!asked(&events));
    composer.cancel_history_search();
    composer.set_has_focus(false);
    composer.handle_key_event(ctrl('v'));
    assert!(!asked(&events));
}

#[test]
fn the_paste_image_key_can_be_rebound() {
    let config = BTreeMap::from([(
        "composer".to_string(),
        BTreeMap::from([("paste_image".to_string(), vec!["f9".to_string()])]),
    )]);
    keymap::install(Keymap::resolve(&config).0);
    let (mut composer, events) = new_composer();
    composer.handle_key_event(key(KeyCode::F(9)));
    assert!(asked(&events));
    composer.handle_key_event(ctrl('v'));
    assert!(!asked(&events));
    keymap::install(Keymap::default());
}

#[test]
fn images_are_numbered_and_a_deleted_one_renumbers_the_rest() {
    let directory = tempfile::tempdir().unwrap();
    let (mut composer, _events) = new_composer();
    composer.set_text_content("compare ".to_string());
    composer.attach_image(pasted(directory.path(), "one.png"));
    composer.textarea.insert_str(" with ");
    composer.attach_image(pasted(directory.path(), "two.png"));
    composer.textarea.insert_str(" and ");
    composer.attach_image(pasted(directory.path(), "three.png"));
    assert_eq!(
        composer.textarea.text(),
        "compare [Image #1] with [Image #2] and [Image #3]"
    );

    // Backspace at the end of the first placeholder deletes it whole.
    composer.textarea.set_cursor("compare [Image #1]".len());
    composer.handle_key_event(key(KeyCode::Backspace));
    assert_eq!(
        composer.textarea.text(),
        "compare  with [Image #1] and [Image #2]"
    );
    assert_eq!(names(&composer.images), ["two.png", "three.png"]);
    // The undo snapshot owns the first image until we submit.
    composer.handle_key_event(key(KeyCode::F(7)));
    assert_eq!(names(&composer.images), ["one.png", "two.png", "three.png"]);
    assert!(directory.path().join("one.png").exists());
    composer.handle_key_event(KeyEvent::new(KeyCode::F(7), KeyModifiers::SHIFT));
    assert_eq!(names(&composer.images), ["two.png", "three.png"]);
    assert!(directory.path().join("two.png").exists());
    assert_eq!(
        composer.textarea.element_payloads(),
        ["[Image #1]", "[Image #2]"]
    );

    let message = submit(&mut composer);
    assert!(!directory.path().join("one.png").exists());
    assert_eq!(message.text, "compare  with [Image #1] and [Image #2]");
    assert_eq!(names(&message.images), ["two.png", "three.png"]);
    assert!(composer.images.is_empty());
    assert!(composer.is_empty());
}

#[test]
fn deleting_a_persons_file_leaves_it_and_an_image_alone_is_a_message() {
    let directory = tempfile::tempdir().unwrap();
    let mine = directory.path().join("mine.png");
    std::fs::write(&mine, png()).unwrap();
    let (mut composer, _events) = new_composer();
    composer.attach_image(MessageImage {
        source: ImageSource::File(mine.clone()),
        name: "mine.png".to_string(),
    });
    composer.handle_key_event(key(KeyCode::Backspace));
    assert!(composer.is_empty());
    assert!(composer.images.is_empty());
    assert!(mine.exists());

    composer.attach_image(pasted(directory.path(), "only.png"));
    let message = submit(&mut composer);
    assert_eq!(message.text, "[Image #1]");
    assert_eq!(names(&message.images), ["only.png"]);
}

#[test]
fn a_pasted_image_path_attaches_the_file_in_each_form() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("my shot.png");
    std::fs::write(&path, png()).unwrap();
    let plain = path.to_string_lossy().into_owned();
    let mut forms = vec![format!("\"{plain}\""), format!("'{plain}'")];
    if cfg!(not(windows)) {
        forms.push(plain.replace(' ', "\\ "));
        forms.push(url::Url::from_file_path(&path).unwrap().to_string());
    }
    for form in forms {
        let (mut composer, events) = new_composer();
        composer.set_text_content("see ".to_string());
        composer.handle_paste(form.clone());
        resolve_paths(&mut composer, &events);
        assert_eq!(composer.textarea.text(), "see [Image #1] ", "{form}");
        assert_eq!(names(&composer.images), ["my shot.png"]);
        assert_eq!(composer.images[0].source, ImageSource::File(path.clone()));
        assert!(errors(&events).is_empty());
    }
}

#[test]
fn a_pasted_path_only_requests_an_image_for_commands_that_accept_it() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("my shot.png");
    std::fs::write(&path, png()).unwrap();
    let quoted = format!("\"{}\"", path.display());

    let (mut composer, events) = new_composer();
    composer.set_text_content("/cd ".into());
    composer.handle_paste(quoted.clone());
    assert!(!asked(&events));
    assert_eq!(composer.textarea.text(), format!("/cd {quoted}"));

    for command in ["/plan ", "/side "] {
        let (mut composer, events) = new_composer();
        composer.set_text_content(command.into());
        composer.handle_paste(quoted.clone());
        resolve_paths(&mut composer, &events);
        assert_eq!(composer.textarea.text(), format!("{command}[Image #1] "));
        assert_eq!(names(&composer.images), ["my shot.png"]);
    }
}

#[test]
fn a_path_that_is_no_image_or_cannot_be_attached_is_pasted_as_text() {
    let directory = tempfile::tempdir().unwrap();
    let notes = directory.path().join("notes.txt");
    std::fs::write(&notes, "text").unwrap();
    let notes = notes.to_string_lossy().into_owned();
    let (mut composer, events) = new_composer();
    composer.handle_paste(notes.clone());
    resolve_paths(&mut composer, &events);
    assert_eq!(composer.textarea.text(), notes);
    assert!(composer.images.is_empty());
    assert!(errors(&events).is_empty());

    // An image of a format the Agent does not send: said why, and text.
    let bitmap = directory.path().join("scan.bmp");
    let mut bytes = b"BM".to_vec();
    bytes.resize(64, 0);
    std::fs::write(&bitmap, bytes).unwrap();
    let bitmap = bitmap.to_string_lossy().into_owned();
    let (mut composer, events) = new_composer();
    composer.handle_paste(bitmap.clone());
    resolve_paths(&mut composer, &events);
    assert_eq!(composer.textarea.text(), bitmap);
    let said = errors(&events);
    assert!(
        said[0].contains("scan.bmp is not a PNG, JPEG, GIF or WebP image"),
        "{said:?}"
    );

    // A `!` command's argument stays its own.
    let image = directory.path().join("a.png");
    std::fs::write(&image, png()).unwrap();
    let image = image.to_string_lossy().into_owned();
    let (mut composer, _events) = new_composer();
    composer.set_text_content("!file ".to_string());
    composer.handle_paste(image.clone());
    assert_eq!(
        composer.current_text_with_pending(),
        format!("!file {image}")
    );
    assert!(composer.images.is_empty());
}

#[test]
fn a_message_carries_at_most_eight_images_and_a_command_none() {
    let directory = tempfile::tempdir().unwrap();
    let (mut composer, events) = new_composer();
    for index in 0..8 {
        assert_eq!(composer.image_attachable(), Ok(()));
        composer.attach_image(pasted(directory.path(), &format!("{index}.png")));
    }
    assert_eq!(
        composer.image_attachable(),
        Err("A message carries at most 8 images; remove one first.".to_string())
    );
    // A ninth pasted path is refused, and stays text.
    let ninth = directory.path().join("ninth.png");
    std::fs::write(&ninth, png()).unwrap();
    composer.handle_paste(ninth.to_string_lossy().into_owned());
    resolve_paths(&mut composer, &events);
    assert_eq!(composer.images.len(), 8);
    assert!(errors(&events)[0].contains("at most 8 images"));

    let (mut composer, _events) = new_composer();
    composer.set_text_content("!ls".to_string());
    assert_eq!(
        composer.image_attachable(),
        Err("A `!` command takes no images.".to_string())
    );
}

#[test]
fn a_message_put_back_goes_before_the_draft_its_images_first() {
    let directory = tempfile::tempdir().unwrap();
    let (mut composer, _events) = new_composer();
    composer.set_text_content("draft ".to_string());
    composer.attach_image(pasted(directory.path(), "draft.png"));
    composer.restore_draft(UserMessage::received(
        "waiting [Image #1] [Image #2]".to_string(),
        vec![
            pasted(directory.path(), "a.png"),
            pasted(directory.path(), "b.png"),
        ],
    ));
    assert_eq!(
        composer.textarea.text(),
        "waiting [Image #1] [Image #2]\ndraft [Image #3]"
    );
    assert_eq!(names(&composer.images), ["a.png", "b.png", "draft.png"]);
    assert_eq!(
        composer.textarea.element_payloads(),
        ["[Image #1]", "[Image #2]", "[Image #3]"]
    );

    // An image its text does not name (another host's message) still
    // shows.
    composer.set_message(UserMessage::received(
        "edited".to_string(),
        vec![pasted(directory.path(), "c.png")],
    ));
    assert_eq!(composer.textarea.text(), "edited [Image #1]");
    assert_eq!(composer.textarea.element_payloads(), ["[Image #1]"]);
}

#[test]
fn a_recalled_message_brings_its_images_back_but_not_a_copy_gone() {
    let directory = tempfile::tempdir().unwrap();
    let (mut composer, _events) = new_composer();
    composer.attach_image(pasted(directory.path(), "kept.png"));
    composer.textarea.insert_str(" and ");
    composer.attach_image(pasted(directory.path(), "sent.png"));
    let sent = submit(&mut composer);

    composer.handle_key_event(key(KeyCode::Up));
    assert_eq!(composer.textarea.text(), "[Image #1] and [Image #2]");
    assert_eq!(names(&composer.images), ["kept.png", "sent.png"]);
    composer.handle_key_event(key(KeyCode::Down));
    assert!(composer.is_empty());

    // Its copy removed once the conversation took it: left out on recall.
    let ImageSource::Pasted(path) = &sent.images[1].source else {
        panic!("a clipboard image");
    };
    std::fs::remove_file(&path.path).unwrap();
    composer.handle_key_event(key(KeyCode::Up));
    assert_eq!(composer.textarea.text(), "[Image #1] and ");
    assert_eq!(names(&composer.images), ["kept.png"]);
}

#[test]
fn ctrl_r_shows_a_match_with_its_images_and_esc_gives_the_draft_back() {
    let directory = tempfile::tempdir().unwrap();
    let (mut composer, _events) = new_composer();
    composer.set_text_content("look ".to_string());
    composer.attach_image(pasted(directory.path(), "old.png"));
    submit(&mut composer);

    composer.set_text_content("mine ".to_string());
    composer.attach_image(pasted(directory.path(), "draft.png"));
    composer.handle_key_event(ctrl('r'));
    composer.on_recent_messages(vec![crate::user_message::UserMessage::stored(
        "look again [Image #1]",
    )]);
    for c in "look".chars() {
        composer.handle_key_event(key(KeyCode::Char(c)));
    }
    assert_eq!(composer.textarea.text(), "look [Image #1]");
    assert_eq!(names(&composer.images), ["old.png"]);
    composer.handle_key_event(key(KeyCode::Esc));
    assert_eq!(composer.textarea.text(), "mine [Image #1]");
    assert_eq!(names(&composer.images), ["draft.png"]);

    // Taken: the match is the draft, its image with it; a stored one has
    // its labels dropped, its images not being read back.
    composer.handle_key_event(ctrl('r'));
    for c in "look".chars() {
        composer.handle_key_event(key(KeyCode::Char(c)));
    }
    composer.handle_key_event(key(KeyCode::Enter));
    assert_eq!(names(&composer.images), ["old.png"]);
    composer.handle_key_event(ctrl('r'));
    for c in "again".chars() {
        composer.handle_key_event(key(KeyCode::Char(c)));
    }
    composer.handle_key_event(key(KeyCode::Enter));
    assert_eq!(composer.textarea.text(), "look again ");
    assert!(composer.images.is_empty());
}

#[test]
fn ctrl_g_keeps_an_unchanged_placeholder_and_drops_a_deleted_ones_image() {
    let directory = tempfile::tempdir().unwrap();
    let (mut composer, _events) = new_composer();
    composer.set_text_content("a ".to_string());
    composer.attach_image(pasted(directory.path(), "one.png"));
    composer.textarea.insert_str(" b ");
    composer.attach_image(pasted(directory.path(), "two.png"));
    let seed = composer.current_text_with_pending();
    assert_eq!(seed, "a [Image #1] b [Image #2]");

    // Unchanged: both stay.
    composer.apply_external_edit(format!("{seed}\n"));
    assert_eq!(composer.textarea.text(), seed);
    assert_eq!(names(&composer.images), ["one.png", "two.png"]);
    assert_eq!(composer.textarea.element_payloads().len(), 2);

    // Moved: both stay where they now are.
    composer.apply_external_edit("[Image #2] before [Image #1]".to_string());
    assert_eq!(composer.textarea.text(), "[Image #2] before [Image #1]");
    assert_eq!(names(&composer.images), ["one.png", "two.png"]);

    // The first deleted, the second written twice: its image once, the
    // copy of the first removed, and the rest numbered again.
    composer.apply_external_edit("only [Image #2], [Image #2]".to_string());
    assert_eq!(composer.textarea.text(), "only [Image #1], [Image #2]");
    assert_eq!(composer.textarea.element_payloads(), ["[Image #1]"]);
    assert_eq!(names(&composer.images), ["two.png"]);
    composer.handle_key_event(key(KeyCode::F(7)));
    assert_eq!(composer.textarea.text(), "[Image #2] before [Image #1]");
    assert!(directory.path().join("one.png").exists());
    composer.handle_key_event(KeyEvent::new(KeyCode::F(7), KeyModifiers::SHIFT));
    assert!(directory.path().join("two.png").exists());
    let message = submit(&mut composer);
    assert!(!directory.path().join("one.png").exists());
    assert_eq!(names(&message.images), ["two.png"]);
}

#[test]
fn a_placeholder_typed_is_text_and_attaches_nothing() {
    let (mut composer, _events) = new_composer();
    composer.handle_paste("[Image #1]".to_string());
    let message = submit(&mut composer);
    assert_eq!(message.text, "[Image #1]");
    assert!(message.images.is_empty());
}

#[test]
fn a_cut_line_retains_real_attachments_links_and_folded_pastes_after_submit() {
    let (mut composer, _) = new_composer();
    let directory = tempfile::tempdir().unwrap();
    composer.set_text_content("send this\n".into());
    let large = "字".repeat(1024);
    composer.handle_paste(large.clone());
    composer.attach_image(pasted(directory.path(), "clip.png"));
    let start = composer.textarea.cursor();
    composer.textarea.insert_str("@file");
    composer
        .textarea
        .mark_link(start..start + 5, "file://work/a".into());
    composer.handle_key_event(ctrl('u'));
    assert_eq!(submit(&mut composer).text, "send this");
    for count in 1..=2 {
        composer.handle_key_event(ctrl('y'));
        assert_eq!(composer.images.len(), count);
        assert_eq!(composer.pending_pastes.len(), count);
        assert_eq!(
            composer.current_text_with_pending().matches(&large).count(),
            count
        );
        assert_eq!(
            composer
                .current_text_with_pending()
                .matches("file://work/a")
                .count(),
            count
        );
    }
    assert!(composer.textarea.text().contains("[Image #2]"));
    assert_ne!(composer.pending_pastes[0].0, composer.pending_pastes[1].0);
    for _ in 0..3 {
        composer.handle_key_event(key(KeyCode::Backspace));
    }
    assert_eq!(composer.images.len(), 1);
    assert_eq!(composer.pending_pastes.len(), 1);
    assert_eq!(
        composer.current_text_with_pending().matches(&large).count(),
        1
    );
    assert!(directory.path().join("clip.png").exists());
}

#[test]
fn a_pending_clipboard_read_holds_submission_even_before_the_app_handles_it() {
    let (mut c, events) = new_composer();
    c.set_text_content("waiting".into());
    c.handle_key_event(ctrl('v'));
    assert!(asked(&events));
    assert!(matches!(
        c.handle_key_event(key(KeyCode::Enter)).0,
        InputResult::None
    ));
    assert_eq!(c.current_text_with_pending(), "waiting");
}

#[test]
fn path_probe_tracks_disjoint_edits_and_ignores_edits_inside_its_range() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("1.png");
    std::fs::write(&path, png()).unwrap();
    let (mut c, events) = new_composer();
    c.set_text_content("see ".into());
    c.handle_paste(path.to_string_lossy().into_owned());
    c.handle_paste("later".into());
    c.textarea.set_cursor(0);
    c.handle_paste("also ".into());
    resolve_paths(&mut c, &events);
    assert_eq!(c.current_text_with_pending(), "also see [Image #1] later");
    assert_eq!(c.textarea.cursor(), 5);
    c.handle_key_event(key(KeyCode::F(7)));
    assert_eq!(c.current_text_with_pending(), "see [Image #1] later");
    assert_eq!(c.textarea.cursor(), 0);
    c.textarea.set_cursor(c.textarea.text().len());
    c.handle_paste(path.to_string_lossy().into_owned());
    c.handle_key_event(key(KeyCode::Backspace));
    let edited = c.current_text_with_pending();
    resolve_paths(&mut c, &events);
    assert_eq!(c.current_text_with_pending(), edited);
    assert_eq!(c.images.len(), 1);
    assert!(!c.paste_pending());
}

#[test]
fn cancelled_or_replaced_targets_do_not_reappear_when_a_worker_finishes() {
    use crate::clipboard::reading::Read;
    for cancel in [true, false] {
        let (mut c, events) = new_composer();
        c.set_text_content("keep".into());
        c.handle_key_event(ctrl('v'));
        let job = events
            .try_iter()
            .find_map(|e| match e {
                AppEvent::ReadPaste(job) => Some(job),
                _ => None,
            })
            .unwrap();
        c.handle_paste(" editing".into());
        if cancel {
            c.handle_key_event(key(KeyCode::Esc));
        } else {
            c.set_text_content("new".into());
        }
        job.slot.finish(Ok(Read::Text("!echo not-sent".into())));
        c.finish_paste();
        assert!(!c.paste_pending());
        if cancel {
            assert_eq!(c.current_text_with_pending(), "keep editing");
            c.handle_key_event(key(KeyCode::F(7)));
            assert_eq!(c.current_text_with_pending(), "keep");
        } else {
            assert_eq!(c.current_text_with_pending(), "new");
        }
    }
}

fn server_image(name: &str) -> MessageImage {
    use hanafubuki_agent_session_types::{
        AgentAttachmentId, AgentImageAttachmentRef, AgentImageDetail, AgentSessionId,
    };
    MessageImage {
        name: name.to_owned(),
        source: ImageSource::Attachment(AgentImageAttachmentRef {
            attachment_id: AgentAttachmentId::from_sha256("a".repeat(64)),
            source_session_id: AgentSessionId::new(1),
            mime_type: "image/png".into(),
            byte_length: 256,
            width: 20,
            height: 10,
            display_name: name.to_owned(),
            detail: AgentImageDetail::Auto,
            tool_output_index: None,
        }),
    }
}

#[test]
fn unnamed_server_images_need_no_dummy_text_even_after_an_external_edit() {
    let (mut c, _events) = new_composer();
    c.set_message(UserMessage {
        images: vec![server_image("draft.png")],
        ..Default::default()
    });
    assert!(!c.is_empty());
    assert!(c.current_text_with_pending().is_empty());
    c.apply_external_edit("\n".into());
    c.handle_key_event(key(KeyCode::Up));
    assert!(c.attachment_selected());
    c.handle_key_event(key(KeyCode::Esc));
    assert!(!c.attachment_selected());
    let message = submit(&mut c);
    assert!(message.text.is_empty());
    assert_eq!(names(&message.images), ["draft.png"]);
}

#[test]
fn selected_server_rows_renumber_both_sources_and_mouse_deletion_is_undoable() {
    use crate::render::renderable::Renderable;
    use ratatui::{
        buffer::Buffer,
        crossterm::event::{MouseButton, MouseEvent, MouseEventKind},
        layout::Rect,
    };
    let directory = tempfile::tempdir().unwrap();
    let (mut c, _events) = new_composer();
    c.set_message(UserMessage {
        images: vec![server_image("first"), server_image("second")],
        ..Default::default()
    });
    c.attach_image(pasted(directory.path(), "local.png"));
    assert_eq!(c.current_text_with_pending(), "[Image #3]");
    let area = Rect::new(4, 3, 46, c.desired_height(46));
    c.render(area, &mut Buffer::empty(area));
    let mut click = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        row: area.y + 1,
        column: area.x + 3,
        modifiers: KeyModifiers::NONE,
    };
    assert!(c.handle_textarea_mouse(click));
    assert!(!c.attachment_selected());
    click.kind = MouseEventKind::Up(MouseButton::Left);
    assert!(c.handle_textarea_mouse(click));
    c.handle_key_event(key(KeyCode::Delete));
    assert_eq!(names(&c.images), ["second", "local.png"]);
    assert_eq!(c.current_text_with_pending(), "[Image #2]");
    c.handle_key_event(key(KeyCode::Backspace));
    assert_eq!(c.current_text_with_pending(), "[Image #1]");
    c.handle_key_event(key(KeyCode::F(7)));
    assert_eq!(c.current_text_with_pending(), "[Image #2]");
    assert_eq!(names(&c.images), ["second", "local.png"]);
}

#[test]
fn repeated_vim_puts_keep_images_and_pastes_independent() {
    let (mut c, _) = new_composer();
    let dir = tempfile::tempdir().unwrap();
    let large = "字".repeat(1024);
    c.handle_paste(large.clone());
    c.attach_image(pasted(dir.path(), "clip.png"));
    c.set_vim_enabled(true);
    c.handle_key_event(key(KeyCode::Esc));
    for ch in "yy2p".chars() {
        c.handle_key_event(key(KeyCode::Char(ch)));
    }
    assert_eq!(c.images.len(), 3);
    assert_eq!(c.pending_pastes.len(), 3);
    assert_eq!(c.current_text_with_pending().matches(&large).count(), 3);
    assert!(c.textarea.text().contains("[Image #3]"));
    for ch in "dd".chars() {
        c.handle_key_event(key(KeyCode::Char(ch)));
    }
    assert_eq!(c.images.len(), 2);
    assert!(c.textarea.text().contains("[Image #2]"));
    c.handle_key_event(key(KeyCode::Char('u')));
    assert_eq!(c.images.len(), 3);
    assert_eq!(c.pending_pastes.len(), 3);
}

fn start_clipboard(
    c: &mut ChatComposer,
    events: &Receiver<AppEvent>,
) -> crate::clipboard::reading::Slot {
    c.handle_key_event(ctrl('v'));
    events
        .try_iter()
        .find_map(|event| match event {
            AppEvent::ReadPaste(job) => Some(job.slot),
            _ => None,
        })
        .expect("clipboard read")
}

#[test]
fn delayed_clipboard_text_stays_in_its_draft_behind_history_search() {
    use crate::clipboard::reading::Read;
    for preview in [false, true] {
        let (mut c, events) = new_composer();
        c.set_text_content("older".into());
        submit(&mut c);
        c.set_text_content("draft ".into());
        let slot = start_clipboard(&mut c, &events);
        c.handle_key_event(ctrl('r'));
        assert!(c.history_search_active());
        if preview {
            c.handle_paste("old".to_owned());
            assert_eq!(c.textarea.text(), "older");
        }
        slot.finish(Ok(Read::Text("new".into())));
        c.finish_paste();
        c.handle_key_event(key(KeyCode::Esc));
        assert!(!c.history_search_active());
        assert_eq!(c.textarea.text(), "draft new");
    }
}

#[test]
fn escape_leaves_the_search_before_cancelling_the_drafts_pending_paste() {
    let (mut c, events) = new_composer();
    let slot = start_clipboard(&mut c, &events);
    c.handle_key_event(ctrl('r'));
    c.handle_key_event(key(KeyCode::Esc));
    assert!(!c.history_search_active());
    assert!(c.paste_pending());
    assert!(slot.result().is_none());
}

#[test]
fn delayed_text_cannot_overwrite_edits_made_in_replace_mode() {
    use crate::clipboard::reading::Read;
    let (mut c, events) = new_composer();
    c.set_text_content("中文".into());
    c.set_vim_enabled(true);
    c.textarea.set_cursor(0);
    c.handle_key_event(key(KeyCode::Esc));
    let slot = start_clipboard(&mut c, &events);
    for ch in "RX".chars() {
        c.handle_key_event(key(KeyCode::Char(ch)));
    }
    assert_eq!(c.textarea.text(), "X文");
    slot.finish(Ok(Read::Text("before ".into())));
    c.finish_paste();
    assert_eq!(c.textarea.text(), "before X文");
    assert_eq!(c.textarea.cursor(), "before X".len());
}

#[test]
fn a_handwritten_label_cannot_claim_an_images_position_on_recall_or_join() {
    let directory = tempfile::tempdir().unwrap();
    let (mut c, _events) = new_composer();
    c.set_text_content("literal [Image #1] and real ".into());
    c.attach_image(pasted(directory.path(), "second.png"));
    let sent = submit(&mut c);
    c.handle_key_event(key(KeyCode::Up));
    let label = "[Image #1]";
    let pos = "literal [Image #1] and real ".len();
    assert_eq!(
        c.textarea.text_element_ranges().collect::<Vec<_>>(),
        vec![pos..pos + label.len()]
    );
    c.apply_external_edit(format!("{}\n", c.current_text_with_pending()));
    assert_eq!(
        c.textarea.text_element_ranges().collect::<Vec<_>>(),
        vec![pos..pos + label.len()]
    );
    c.set_text_content("first ".into());
    c.attach_image(pasted(directory.path(), "first.png"));
    let first = submit(&mut c);
    c.set_message(UserMessage::join([first, sent]));
    assert_eq!(
        c.current_text_with_pending(),
        "first [Image #1]\nliteral [Image #1] and real [Image #2]"
    );
    c.handle_key_event(key(KeyCode::Backspace));
    assert_eq!(
        c.current_text_with_pending(),
        "first [Image #1]\nliteral [Image #1] and real "
    );
    assert_eq!(names(&c.images), ["first.png"]);
}

#[test]
fn losing_a_temporary_image_keeps_a_paste_and_the_next_label_at_their_offsets() {
    let directory = tempfile::tempdir().unwrap();
    let (mut c, _events) = new_composer();
    c.attach_image(pasted(directory.path(), "lost.png"));
    let large = format!("{} [Image #2]", "字".repeat(1100));
    c.handle_paste(large.clone());
    c.attach_image(pasted(directory.path(), "kept.png"));
    let first = submit(&mut c);
    std::fs::remove_file(directory.path().join("lost.png")).unwrap();
    c.set_message(first);
    assert_eq!(c.current_text_with_pending(), format!("{large}[Image #1]"));
    assert_eq!(names(&c.images), ["kept.png"]);
    assert_eq!(c.pending_pastes.len(), 1);
    c.handle_key_event(key(KeyCode::Backspace));
    assert!(c.images.is_empty());
    assert_eq!(c.current_text_with_pending(), large);
}
