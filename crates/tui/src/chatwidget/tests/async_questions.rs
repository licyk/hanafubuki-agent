use super::*;
use hanafubuki_agent::AgentAsyncQuestion;

#[test]
fn async_questions_skip_dismiss_external_replies_and_ignore_replayed_calls() {
    let (mut chat, events) = chat();
    chat.handle_turn_update(TurnUpdate::Started);
    let ask = |call: &str| {
        TurnUpdate::AsyncQuestions(
            call.into(),
            vec![
                AgentAsyncQuestion {
                    title: "First?".into(),
                    options: None,
                },
                AgentAsyncQuestion {
                    title: "Second?".into(),
                    options: None,
                },
            ],
        )
    };
    chat.handle_turn_update(TurnUpdate::SteeringConsumed(
        1,
        vec![AgentAsyncQuestion::item_id("later", 0)],
    ));
    chat.handle_turn_update(ask("later"));
    chat.handle_key_event(KeyEvent::new(KeyCode::Left, KeyModifiers::SHIFT));
    assert!(screen(&chat, 80).contains("Second?"));
    chat.handle_key_event(KeyEvent::new(KeyCode::Char(']'), KeyModifiers::CONTROL));
    chat.handle_turn_update(ask("later"));
    assert!(!screen(&chat, 80).contains("to answer"));
    chat.handle_turn_update(ask("live"));
    chat.handle_key_event(KeyEvent::new(KeyCode::Left, KeyModifiers::SHIFT));
    chat.handle_turn_update(TurnUpdate::SteeringConsumed(
        2,
        vec![AgentAsyncQuestion::item_id("live", 0)],
    ));
    assert!(screen(&chat, 80).contains("Second?"));
    chat.handle_turn_update(TurnUpdate::SteeringConsumed(3, vec!["live".into()]));
    assert!(!screen(&chat, 80).contains("Question 1"));
    chat.handle_turn_update(TurnUpdate::Ended(TurnEnd::Completed));
    chat.handle_turn_update(ask("live"));
    assert!(!screen(&chat, 80).contains("to answer"));
    assert!(drain(&events).1.is_empty());
}

#[test]
fn async_questions_require_painting_a_whole_suggestion_before_it_can_be_sent() {
    let (mut chat, events) = chat();
    chat.handle_turn_update(TurnUpdate::Started);
    let option = (1..=20)
        .map(|i| format!("Line {i}"))
        .collect::<Vec<_>>()
        .join("\n");
    chat.handle_turn_update(TurnUpdate::AsyncQuestions(
        "long".into(),
        vec![AgentAsyncQuestion {
            title: "Proceed?".into(),
            options: Some(vec![option.clone()]),
        }],
    ));
    chat.handle_key_event(KeyEvent::new(KeyCode::Left, KeyModifiers::SHIFT));
    let view = Rect::new(0, 0, 40, 7);
    let paint = |chat: &ChatWidget| {
        chat.bottom_pane
            .command_view("request_user_input_async")
            .unwrap()
            .render(view, &mut Buffer::empty(view))
    };
    paint(&chat);
    chat.handle_key_event(key(KeyCode::Enter));
    assert!(drain(&events).1.is_empty());
    for _ in 0..12 {
        paint(&chat);
        chat.handle_key_event(key(KeyCode::PageDown));
    }
    chat.handle_key_event(key(KeyCode::Enter));
    let ops = drain(&events).1;
    let [Op::Steer { message, .. }] = ops.as_slice() else {
        panic!("Unexpected operations: {ops:?}")
    };
    assert_eq!(
        hanafubuki_agent::AgentAsyncQuestionReply::from_message(&message.text)[0].answer,
        option
    );
}

#[test]
fn question_navigation_keeps_drafts_and_retrieves_only_an_available_queue_tail() {
    let (mut chat, events) = chat();
    chat.handle_turn_update(TurnUpdate::Started);
    chat.handle_turn_update(TurnUpdate::AsyncQuestions(
        "stack".into(),
        ["One?", "Two?"]
            .into_iter()
            .map(|title| AgentAsyncQuestion {
                title: title.into(),
                options: None,
            })
            .collect(),
    ));
    let forward = KeyEvent::new(KeyCode::Up, KeyModifiers::ALT);
    let back = KeyEvent::new(KeyCode::Down, KeyModifiers::ALT);
    chat.handle_key_event(forward);
    chat.handle_paste("first answer".into());
    chat.handle_key_event(forward);
    assert!(screen(&chat, 100).contains("Two?"));
    chat.handle_key_event(forward);
    assert!(
        screen(&chat, 100).contains("Two?"),
        "no queue item to recall"
    );
    chat.handle_key_event(back);
    assert!(screen(&chat, 100).contains("first answer"));
    chat.handle_key_event(back);
    assert!(!chat.async_questions.expanded());
    chat.queue_user_message(UserMessage::from_text("queued"));
    let row = queued_receipt(&events, "queued", false);
    let id = row.id.clone();
    chat.handle_key_event(forward);
    assert!(screen(&chat, 100).contains("first answer"));
    chat.handle_key_event(forward);
    chat.handle_key_event(forward);
    assert!(
        chat.async_questions.expanded(),
        "the server has not accepted the input"
    );
    chat.handle_turn_update(TurnUpdate::InputProgress(row));
    chat.handle_key_event(forward);
    assert!(matches!(
        drain(&events).1.as_slice(),
        [Op::ReleaseInput { .. }]
    ));
    assert!(chat.async_questions.expanded(), "withdrawal is pending");
    chat.handle_turn_update(TurnUpdate::InputRecalled(id, "queued".into()));
    assert_eq!(chat.composer_text(), "queued");
    assert!(!chat.async_questions.expanded());
    chat.handle_key_event(forward);
    chat.handle_key_event(key(KeyCode::Esc));
    assert!(!chat.async_questions.expanded());
    assert!(drain(&events).1.is_empty());
}

#[test]
fn optional_question_rebinds_skip_and_observes_live_escape_policy() {
    let (mut chat, events) = chat();
    chat.handle_turn_update(TurnUpdate::Started);
    chat.handle_turn_update(TurnUpdate::AsyncQuestions(
        "stack".into(),
        ["One?", "Two?"]
            .into_iter()
            .map(|title| AgentAsyncQuestion {
                title: title.into(),
                options: None,
            })
            .collect(),
    ));
    let bindings = [(
        "chat".into(),
        [("skip_question".into(), vec!["f11 x".into()])].into(),
    )]
    .into();
    let (map, warnings) = keymap::Keymap::resolve(&bindings);
    assert!(warnings.is_empty(), "{warnings:?}");
    keymap::install(map);
    chat.handle_key_event(KeyEvent::new(KeyCode::Left, KeyModifiers::SHIFT));
    let prompts = screen(&chat, 120);
    assert!(
        prompts.contains("f11 x skip") && prompts.contains("esc back"),
        "{prompts}"
    );
    chat.handle_key_event(KeyEvent::new(KeyCode::Char(']'), KeyModifiers::CONTROL));
    assert!(screen(&chat, 120).contains("One?"));
    chat.handle_key_event(key(KeyCode::F(11)));
    chat.handle_key_event(key(KeyCode::Char('x')));
    assert!(screen(&chat, 120).contains("Two?"));
    chat.set_preferences(AgentTuiPreferences {
        question_esc_back: false,
        ..Default::default()
    });
    assert!(screen(&chat, 120).contains("esc interrupt"));
    chat.handle_key_event(key(KeyCode::Esc));
    assert!(matches!(drain(&events).1.as_slice(), [Op::Interrupt]));
    keymap::install(keymap::Keymap::default());
}

#[test]
fn skip_also_accepts_the_legacy_c0_key_unless_a_binding_needs_it() {
    let key = key(KeyCode::Char('\u{1d}'));
    assert!(keymap::Keymap::default().matches(keymap::Action::SkipQuestion, &key));
    let (map, warnings) = keymap::Keymap::resolve(
        &[(
            "composer".into(),
            [("external_editor".into(), vec!["ctrl-5".into()])].into(),
        )]
        .into(),
    );
    assert!(warnings.is_empty(), "{warnings:?}");
    assert!(map.matches(keymap::Action::ExternalEditor, &key));
    assert!(!map.matches(keymap::Action::SkipQuestion, &key));
}

#[test]
fn inline_answer_edits_are_literal_undoable_and_separate_from_the_prompt() {
    let (mut chat, events) = chat();
    chat.set_composer_text("!main".into());
    chat.handle_turn_update(TurnUpdate::Started);
    chat.handle_turn_update(TurnUpdate::AsyncQuestions(
        "ask".into(),
        vec![AgentAsyncQuestion {
            title: "What?".into(),
            options: None,
        }],
    ));
    let open = KeyEvent::new(KeyCode::Left, KeyModifiers::SHIFT);
    chat.handle_key_event(open);
    for ch in "!pwd".chars() {
        chat.handle_key_event(key(KeyCode::Char(ch)));
    }
    chat.handle_key_event(KeyEvent::new(KeyCode::Enter, KeyModifiers::SHIFT));
    chat.handle_paste("/tmp/photo.png\r\n@file $skill".into());
    assert!(screen(&chat, 100).contains("@file $skill"));
    chat.handle_key_event(key(KeyCode::F(7)));
    assert!(!screen(&chat, 100).contains("@file $skill"));
    chat.handle_key_event(key(KeyCode::Esc));
    assert_eq!(chat.composer_text(), "!main");
    chat.handle_key_event(open);
    chat.handle_key_event(KeyEvent::new(KeyCode::F(7), KeyModifiers::SHIFT));
    chat.handle_key_event(key(KeyCode::Enter));
    let ops = drain(&events).1;
    let [Op::Steer { message, .. }] = ops.as_slice() else {
        panic!("unexpected operations {ops:?}")
    };
    let reply = hanafubuki_agent::AgentAsyncQuestionReply::from_message(&message.text);
    assert_eq!(reply[0].answer, "!pwd\n/tmp/photo.png\n@file $skill");
    assert_eq!(chat.composer_text(), "!main");
}

#[test]
fn external_answer_keeps_the_locally_edited_selection_as_an_inert_quote() {
    use ratatui::crossterm::event::{
        MouseButton::Left,
        MouseEvent,
        MouseEventKind::{Down, Drag, Up},
    };
    let (mut chat, events) = chat();
    chat.handle_turn_update(TurnUpdate::Started);
    chat.set_composer_text("!echo".into());
    chat.handle_turn_update(TurnUpdate::AsyncQuestions(
        "call".into(),
        vec![AgentAsyncQuestion {
            title: "Confirm?".into(),
            options: None,
        }],
    ));
    chat.handle_key_event(KeyEvent::new(KeyCode::Left, KeyModifiers::SHIFT));
    chat.handle_paste("which files".into());
    let shown = screen(&chat, 100);
    let (y, x) = shown
        .lines()
        .enumerate()
        .find_map(|(y, l)| l.find("which").map(|x| (y, x)))
        .unwrap();
    for (kind, offset) in [(Down(Left), 0), (Drag(Left), 5), (Up(Left), 5)] {
        assert!(chat.handle_picker_mouse(MouseEvent {
            kind,
            column: (x + offset) as u16,
            row: y as u16,
            modifiers: KeyModifiers::NONE
        }));
    }
    assert_eq!(chat.selected_text(None).as_deref(), Some("which"));
    chat.handle_paste("!all".into());
    chat.handle_turn_update(TurnUpdate::SteeringConsumed(1, vec!["call".into()]));
    chat.handle_turn_update(TurnUpdate::SteeringConsumed(1, vec!["call".into()]));
    assert!(!chat.async_questions.expanded());
    assert_eq!(chat.composer_text(), "!echo\n\n> Confirm?\n\n!all files");
    assert_eq!(
        chat.bottom_pane.composer.input_kind(),
        crate::user_message::InputKind::Message
    );
    assert!(drain(&events).1.is_empty());
}

#[test]
fn vim_owns_pending_edits_search_and_escape_on_an_optional_answer() {
    let (mut chat, events) = chat();
    chat.set_composer_text("!main".into());
    chat.handle_turn_update(TurnUpdate::Started);
    chat.handle_turn_update(TurnUpdate::AsyncQuestions(
        "ask".into(),
        vec![AgentAsyncQuestion {
            title: "Command?".into(),
            options: None,
        }],
    ));
    let open = KeyEvent::new(KeyCode::Left, KeyModifiers::SHIFT);
    chat.handle_key_event(open);
    chat.set_vim_enabled(true);
    for ch in "!echo one".chars() {
        chat.handle_key_event(key(KeyCode::Char(ch)));
    }
    chat.handle_key_event(key(KeyCode::Esc));
    assert!(chat.async_questions.expanded());
    assert!(screen(&chat, 100).contains("NORMAL"));
    for ch in "gg/one".chars() {
        chat.handle_key_event(key(KeyCode::Char(ch)));
    }
    assert!(screen(&chat, 100).contains("/one"));
    chat.handle_key_event(key(KeyCode::Enter));
    chat.handle_key_event(key(KeyCode::Char('d')));
    chat.handle_key_event(key(KeyCode::Enter));
    assert!(chat.async_questions.expanded());
    for ch in "cwtwo".chars() {
        chat.handle_key_event(key(KeyCode::Char(ch)));
    }
    chat.handle_key_event(key(KeyCode::Esc));
    assert!(chat.async_questions.expanded());
    chat.handle_key_event(key(KeyCode::Esc));
    assert!(!chat.async_questions.expanded());
    assert!(drain(&events).1.is_empty());
    chat.handle_key_event(open);
    chat.handle_key_event(key(KeyCode::Enter));
    let ops = drain(&events).1;
    let [Op::Steer { message, .. }] = ops.as_slice() else {
        panic!("{ops:?}");
    };
    let reply = hanafubuki_agent::AgentAsyncQuestionReply::from_message(&message.text);
    assert_eq!(reply[0].answer, "!echo two");
    assert_eq!(chat.composer_text(), "!main");
}

#[test]
fn optional_question_clicks_select_only_the_row_seen_at_both_ends() {
    use ratatui::crossterm::event::{
        MouseButton::Left,
        MouseEvent,
        MouseEventKind::{Down, Up},
    };
    let (mut chat, events) = chat();
    chat.handle_turn_update(TurnUpdate::Started);
    chat.handle_turn_update(TurnUpdate::AsyncQuestions(
        "pick".into(),
        vec![AgentAsyncQuestion {
            title: "Pick one".into(),
            options: Some(vec!["One".into(), "Two".into()]),
        }],
    ));
    chat.handle_key_event(KeyEvent::new(KeyCode::Left, KeyModifiers::SHIFT));
    let paint = |chat: &ChatWidget| {
        let area = Rect::new(8, 3, 32, 14);
        let mut buf = Buffer::empty(area);
        let view = chat
            .bottom_pane
            .command_view("request_user_input_async")
            .unwrap();
        view.render(area, &mut buf);
        let mut hits = vec![];
        view.hover_targets(&mut hits);
        assert!(
            hits.iter().any(|r| r.width < area.width),
            "the footer is also clickable"
        );
        hits.retain(|r| r.width == area.width);
        assert_eq!(hits.len(), 3);
        (hits, buf)
    };
    let (hits, _) = paint(&chat);
    let mouse = |kind, i: usize| MouseEvent {
        kind,
        column: hits[i].x,
        row: hits[i].y,
        modifiers: KeyModifiers::NONE,
    };
    chat.handle_picker_mouse(mouse(Down(Left), 1));
    chat.handle_picker_mouse(mouse(Up(Left), 0));
    assert_eq!(paint(&chat).1[(hits[0].x, hits[0].y)].symbol(), "›");
    chat.handle_picker_mouse(mouse(Down(Left), 1));
    chat.handle_picker_mouse(mouse(Up(Left), 1));
    assert_eq!(paint(&chat).1[(hits[1].x, hits[1].y)].symbol(), "›");
    assert!(drain(&events).1.is_empty());
}
