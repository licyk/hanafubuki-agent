//! A message's images through the chat: a steer carries them, and its
//! clipboard copies live as long as any draft needs them; steers sent together are
//! renumbered; a message put back keeps them; one a model is known not to
//! read, or a `!` command with images, stays in the composer.

use std::path::Path;

use super::*;
use crate::agent_bridge::SessionStatus;
use crate::user_message::{ImageSource, MessageImage, UserMessage};

/// A clipboard image's copy at `directory/name`.
fn pasted(directory: &Path, name: &str) -> MessageImage {
    let path = directory.join(name);
    std::fs::write(&path, b"png").unwrap();
    MessageImage {
        source: ImageSource::pasted(path),
        name: name.to_string(),
    }
}

fn with_image(text: &str, image: MessageImage) -> UserMessage {
    UserMessage {
        pastes: Vec::new(),
        command: None,
        kind: Default::default(),
        text: text.to_string(),
        images: vec![image],
    }
}

fn copy_exists(image: &MessageImage) -> bool {
    match &image.source {
        ImageSource::Pasted(path) => path.path.exists(),
        _ => panic!("a clipboard image"),
    }
}

#[test]
fn a_steer_keeps_images_alive_until_the_last_message_drops() {
    let directory = tempfile::tempdir().unwrap();
    let image = pasted(directory.path(), "clipboard-1.png");
    let (mut chat, events) = chat();
    chat.handle_turn_update(TurnUpdate::Started);
    drain(&events);
    let message = with_image("[Image #1] look", image.clone());
    chat.submit_user_message(message.clone());
    assert_eq!(
        drain(&events).1,
        vec![Op::Steer {
            turn: None,
            id: 0,
            message
        }]
    );

    // Taken but not read yet: the copy stays.
    chat.handle_turn_update(TurnUpdate::Steered {
        id: 0,
        outcome: SteerOutcome::Accepted(1),
    });
    assert!(copy_exists(&image));
    chat.handle_turn_update(TurnUpdate::SteeringConsumed(1, Vec::new()));
    let cells = trimmed(drain(&events).0);
    assert_eq!(cells, ["› [Image #1] look\n  [Image #1: clipboard-1.png]"]);
    assert!(copy_exists(&image));
    drop(image);
    assert!(!directory.path().join("clipboard-1.png").exists());
}

#[test]
fn steers_sent_together_are_renumbered_and_an_interrupt_puts_them_back_whole() {
    let directory = tempfile::tempdir().unwrap();
    let (mut chat, events) = chat();
    chat.handle_turn_update(TurnUpdate::Started);
    let first = pasted(directory.path(), "a.png");
    let second = pasted(directory.path(), "b.png");
    chat.submit_user_message(with_image("[Image #1] first", first.clone()));
    chat.handle_turn_update(TurnUpdate::Steered {
        id: 0,
        outcome: SteerOutcome::Accepted(1),
    });
    chat.submit_user_message(with_image("second [Image #1]", second.clone()));
    chat.handle_turn_update(TurnUpdate::Steered {
        id: 1,
        outcome: SteerOutcome::Accepted(2),
    });
    drain(&events);

    // Ctrl-C: the steers the turn did not read come back, copies kept.
    chat.handle_turn_update(TurnUpdate::Ended(TurnEnd::Interrupted));
    assert_eq!(
        chat.bottom_pane.composer_text(),
        "[Image #1] first\nsecond [Image #2]"
    );
    assert!(copy_exists(&first) && copy_exists(&second));

    // Sent again, they are one message with both images.
    chat.handle_key_event(key(KeyCode::Enter));
    let (_, ops) = drain(&events);
    let [Op::UserInput(sent)] = ops.as_slice() else {
        panic!("{ops:?}");
    };
    assert_eq!(sent.text, "[Image #1] first\nsecond [Image #2]");
    assert_eq!(sent.images, [first, second]);
}

#[test]
fn a_message_with_images_a_model_does_not_read_stays_in_the_composer() {
    let directory = tempfile::tempdir().unwrap();
    let (mut chat, events) = chat();
    chat.handle_turn_update(TurnUpdate::SessionStatus(Box::new(SessionStatus {
        advisor: None,
        agent_label: "Main agent".to_string(),
        session_id: AgentSessionId::new(1),
        title: None,
        model: "text-only".to_string(),
        reasoning_effort: None,
        usage: None,
        task_progress: None,
        permission_mode: None,
        goal: None,
        git_branch: None,
        compression: None,
        role: None,
        images_refused: Some("reported".to_string()),
        tree_background: None,
        background: None,
    })));
    let image = pasted(directory.path(), "a.png");
    chat.submit_user_message(with_image("[Image #1] what is it?", image.clone()));
    let (cells, ops) = drain(&events);
    assert!(ops.is_empty(), "{ops:?}");
    assert_eq!(
        trimmed(cells),
        ["■ This model does not read images (reported); remove the image or switch with /model."]
    );
    assert_eq!(chat.bottom_pane.composer_text(), "[Image #1] what is it?");
    assert!(copy_exists(&image));

    // Without its image it goes.
    chat.submit_user_message("what is it?".into());
    assert_eq!(drain(&events).1, vec![Op::UserInput("what is it?".into())]);
}

#[test]
fn a_command_with_images_stays_in_the_composer() {
    let directory = tempfile::tempdir().unwrap();
    let (mut chat, events) = chat();
    let mut command = with_image("!ls [Image #1]", pasted(directory.path(), "a.png"));
    command.kind = crate::user_message::InputKind::Shell;
    chat.submit_user_message(command);
    let (cells, ops) = drain(&events);
    assert!(ops.is_empty(), "{ops:?}");
    assert_eq!(
        trimmed(cells),
        ["■ A `!` command takes no images; remove them first."]
    );
    assert_eq!(chat.bottom_pane.composer_text(), "!ls [Image #1]");
}

#[test]
fn a_failed_plan_switch_restores_the_command_and_attachment_without_submitting() {
    let (mut chat, events) = chat();
    let directory = tempfile::tempdir().unwrap();
    let image = pasted(directory.path(), "diagram.png");
    let task = with_image("Study [Image #1]", image.clone());
    drain(&events);
    chat.handle_turn_update(TurnUpdate::PlanEntered(task, Err("session busy".into())));
    assert_eq!(chat.mode, hanafubuki_agent::AgentSessionMode::Default);
    assert!(chat
        .external_editor_seed()
        .contains("/plan Study [Image #1]"));
    assert!(copy_exists(&image));
    assert!(drain(&events).1.is_empty());
}
