//! `/side` end to end over the standalone Agent: refused before the first
//! message and while a review runs; opened (in scrollback mode, a switch
//! to it), its messages sent to the side session, left with Esc, shown
//! again with `/side`, and closed; in fullscreen, a pane beside the
//! transcript that the leader's keys and the pointer focus.

use std::time::Duration;

use hanafubuki_agent::test_support::assistant_events;
use hanafubuki_agent::{AgentSessionId, AgentSessionOrigin};
use ratatui::crossterm::event::{KeyCode, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};

use super::Harness;
use crate::app_event::AppEvent;
use crate::transcript_mode::TranscriptMode;

impl Harness {
    pub(super) fn wait_for_side_to_close(&mut self) {
        self.pump_until("the tab to close", |h| {
            h.app.active_sidebar_chat().is_none()
        });
        assert!(!self.screen().contains("Side conversation closed."));
        assert!(!self.transcript().contains("Side conversation closed."));
        assert!(!self.app.chat_widget.report_open());
    }

    fn session(&self) -> AgentSessionId {
        self.app.bridge.session_id().unwrap()
    }

    fn origin(&self, session_id: AgentSessionId) -> Option<AgentSessionOrigin> {
        let agent = self.runtime.slot().agent().unwrap();
        agent
            .snapshot(session_id)
            .ok()
            .and_then(|snapshot| snapshot.origin)
    }

    fn snapshot_screen(&self) -> String {
        self.screen()
            .lines()
            .map(str::trim_end)
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn leader(&mut self, code: KeyCode) {
        self.key_with(KeyCode::Char('x'), KeyModifiers::CONTROL);
        self.key(code);
    }

    pub(super) fn click(&mut self, column: u16, row: u16) {
        let event = |kind| {
            AppEvent::Mouse(MouseEvent {
                kind,
                column,
                row,
                modifiers: KeyModifiers::NONE,
            })
        };
        assert!(self.app.handle_event(
            &mut self.tui,
            event(MouseEventKind::Down(MouseButton::Left))
        ));
        assert!(self
            .app
            .handle_event(&mut self.tui, event(MouseEventKind::Up(MouseButton::Left))));
    }
}

#[test]
fn a_side_conversation_opens_while_the_first_turn_still_runs() {
    let mut harness = Harness::start_timed(
        vec![(assistant_events("Hi."), Duration::from_secs(2))],
        true,
        TranscriptMode::Terminal,
    );
    harness.type_and_submit("Hello.");
    harness.pump_until("the first turn's request", |harness| {
        harness.server.requests().len() == 1
    });

    // The conversation has started and its answer has not come: the side
    // conversation opens beside it.
    harness.type_and_submit("/side");
    let screen = harness.pump_until_screen_shows("Side conversation · fixture-model");
    assert!(
        !screen.contains("unavailable until the current conversation"),
        "{screen}"
    );
    let side = harness.session();
    assert_eq!(harness.origin(side), Some(AgentSessionOrigin::Side));
    harness.pump_until_turn_ends();
    harness.type_and_submit("/close");
    harness.wait_for_side_to_close();
    assert_eq!(harness.origin(side), None);
}

#[test]
fn a_side_conversation_takes_its_own_messages_and_esc_returns_to_the_main_one() {
    let mut harness = Harness::start(vec![
        assistant_events("Hi."),
        assistant_events("Four."),
        assistant_events("Five."),
    ]);
    harness.type_and_submit("/side");
    harness.pump_until_screen_shows("'/side' is unavailable until the current conversation");

    let parent = harness.answered("Hello.", "Hi.");
    harness.type_and_submit("/btw What is 2 + 2?");
    harness.pump_until_screen_shows("Four.");
    harness.pump_until_turn_ends();
    let side = harness.session();
    assert_ne!(side, parent);
    assert_eq!(harness.app.main_session_id(), Some(parent));
    assert_eq!(harness.origin(side), Some(AgentSessionOrigin::Side));
    assert!(harness
        .screen()
        .contains("Side conversation · ctrl-x x or /close closes · Esc returns"));
    let request = String::from_utf8(harness.server.requests()[1].body.clone()).unwrap();
    assert!(request.contains("What is 2 + 2?"));
    assert!(
        request.contains("Hello."),
        "the side reads the main history"
    );

    // Its composer offers its own commands: /model and /effort run there
    // now, /role does not. Nothing is submitted, so no request is made.
    for (typed, offered) in [("/mo", "/model"), ("/ef", "/effort")] {
        for character in typed.chars() {
            harness.key(KeyCode::Char(character));
        }
        let popup = harness.pump_until_screen_shows("esc close");
        assert!(popup.contains(offered), "{typed}: {popup}");
        harness.key_with(
            KeyCode::Char('u'),
            ratatui::crossterm::event::KeyModifiers::CONTROL,
        );
        assert_eq!(harness.app.chat_widget.composer_text(), "", "{typed}");
    }
    for character in "/ro".chars() {
        harness.key(KeyCode::Char(character));
    }
    harness.app.draw(&mut harness.tui).unwrap();
    assert!(
        harness.app.chat_widget.no_modal_or_popup_active(),
        "{}",
        harness.screen()
    );
    harness.key_with(
        KeyCode::Char('u'),
        ratatui::crossterm::event::KeyModifiers::CONTROL,
    );
    harness.key(KeyCode::Esc);
    harness.pump_until_screen_shows("Main conversation");
    assert_eq!(harness.session(), parent);
    assert!(!harness.transcript().contains("Four."));

    harness.type_and_submit("/side");
    harness.pump_until("the same chat", |h| h.session() == side);
    harness.type_and_submit("/side And 2 + 3?");
    harness.pump_until_screen_shows("Five.");
    harness.pump_until_turn_ends();
    let second = harness.session();
    assert_ne!(second, side);
    assert_eq!(harness.app.main_session_id(), Some(parent));
    let request = String::from_utf8(harness.server.requests()[2].body.clone()).unwrap();
    assert_eq!(request.matches("And 2 + 3?").count(), 1);
    assert!(!request.contains("What is 2 + 2?"));
    assert_eq!(harness.app.sidebar_chats().len(), 2);

    harness.type_and_submit("/side close");
    harness.wait_for_side_to_close();
    assert_eq!(harness.session(), parent);
    assert_eq!(harness.origin(second), None);
    assert_eq!(harness.origin(side), Some(AgentSessionOrigin::Side));
    harness.type_and_submit("/btw");
    harness.pump_until("the first conversation restored", |h| h.session() == side);
    assert!(harness.transcript().contains("Four."));
    harness.type_and_submit("/close");
    harness.wait_for_side_to_close();
    assert_eq!(harness.session(), parent);
    assert_eq!(harness.origin(side), None);
    assert_eq!(harness.server.requests().len(), 3);
}

#[test]
fn hidden_side_chats_finish_in_their_own_transcript_and_restore_their_drafts() {
    let mut harness = Harness::start_timed(
        vec![
            (assistant_events("Main answer."), Duration::ZERO),
            (
                assistant_events("Saved answer."),
                Duration::from_millis(400),
            ),
        ],
        true,
        TranscriptMode::Terminal,
    );
    let parent = harness.answered("Parent message.", "Main answer.");
    harness.app.new_side_chat(&mut harness.tui, true);
    harness.pump_until("the saved chat to open", |h| {
        h.app.active_sidebar_chat().is_some()
    });
    let saved = harness.session();
    harness.type_and_submit("Saved question.");
    harness.pump_until("the saved turn to begin", |h| {
        h.server.requests().len() == 2
    });
    harness
        .app
        .chat_widget
        .set_composer_text("saved draft".into());
    harness.app.new_side_chat(&mut harness.tui, false);
    harness.pump_until("a second chat", |h| {
        h.app.active_sidebar_chat().is_some_and(|id| id != saved)
    });
    let temporary = harness.session();
    harness
        .app
        .chat_widget
        .set_composer_text("other draft".into());
    harness.pump_until("the hidden answer to finish", |h| {
        h.runtime
            .slot()
            .agent()
            .unwrap()
            .snapshot(saved)
            .unwrap()
            .turn
            .is_some_and(|turn| turn.phase.is_terminal())
    });
    assert!(!harness.transcript().contains("Saved answer."));
    harness.app.select_side_chat(&mut harness.tui, saved);
    harness.pump_until("saved answer to render", |h| {
        h.transcript().contains("Saved answer.")
    });
    assert_eq!(harness.app.chat_widget.composer_text(), "saved draft");
    harness.app.close_side_tab(&mut harness.tui, saved, false);
    harness.pump_until("saved tab to close", |h| {
        h.app.active_sidebar_chat().is_none()
    });
    harness.app.select_side_chat(&mut harness.tui, saved);
    harness.pump_until("persisted answer to reopen", |h| {
        h.app.active_sidebar_chat() == Some(saved) && h.transcript().contains("Saved answer.")
    });
    assert!(!harness.transcript().contains("Parent message."));
    assert!(harness.app.chat_widget.composer_is_empty());
    harness.app.select_side_chat(&mut harness.tui, temporary);
    assert_eq!(harness.app.chat_widget.composer_text(), "other draft");
    harness.app.close_side_tab(&mut harness.tui, saved, true);
    harness.pump_until("saved chat to be archived", |h| {
        h.runtime
            .slot()
            .agent()
            .unwrap()
            .saved_side_conversations(parent)
            .unwrap()
            .is_empty()
    });
    assert_eq!(harness.app.active_sidebar_chat(), Some(temporary));
}

/// A stream update of the main conversation that the loop held back (`incoming`)
/// belongs to the main conversation, even while the side conversation sits in
/// the app's focused fields when it is flushed.
#[test]
fn main_stream_rows_flushed_while_a_side_chat_is_focused_stay_in_the_main_one() {
    let mut harness = Harness::start(vec![assistant_events("Hi.")]);
    let parent = harness.answered("Hello.", "Hi.");
    harness.type_and_submit("/side");
    harness.pump_until("the side conversation focused", |harness| {
        harness.app.workspace.second_focused()
    });
    let side = harness.session();
    assert_ne!(side, parent);
    let tail = crate::history_cell::LiveCell::new(crate::history_cell::StreamTailCell::new(
        crate::history_cell::StreamId::next(),
    ));
    harness
        .app
        .incoming
        .push(crate::streaming::controller::StreamUpdate {
            tail,
            committed: vec![Box::new(crate::history_cell::new_info_event(
                "main stream row".to_string(),
                None,
            ))],
            shown: None,
            ended: false,
        });
    // The next event flushes what the loop held before it is routed.
    assert!(harness.app.handle_event(&mut harness.tui, AppEvent::Redraw));
    assert_eq!(harness.app.bridge.session_id(), Some(side));
    assert!(
        !harness.transcript().contains("main stream row"),
        "the main stream row leaked into the side conversation:\n{}",
        harness.transcript()
    );
    harness.key_with(KeyCode::Char('/'), KeyModifiers::CONTROL);
    harness.pump_until("the main conversation focused", |harness| {
        !harness.app.workspace.second_focused()
    });
    assert!(
        harness.transcript().contains("main stream row"),
        "the row reached the main conversation:\n{}",
        harness.transcript()
    );
}

#[test]
fn an_unavailable_side_command_keeps_its_literal_argument_in_the_parent() {
    let mut harness = Harness::start(Vec::new());
    harness.type_and_submit("/btw !echo no");
    harness.pump_until_screen_shows("'/side' is unavailable until the current conversation");
    assert_eq!(harness.app.chat_widget.composer_text(), "/side !echo no");
    assert!(harness.server.requests().is_empty());
}

#[test]
fn a_late_side_error_only_returns_the_matching_held_message() {
    let mut harness = Harness::start(Vec::new());
    let id = uuid::Uuid::new_v4();
    harness.app.chat_widget.opening_side = Some((id, Some("!keep literal".into())));
    harness
        .app
        .chat_widget
        .set_composer_message("new draft".into());
    for request in [uuid::Uuid::new_v4(), id, id] {
        harness.app.handle_event(
            &mut harness.tui,
            AppEvent::Workspace(crate::app::WorkspaceEvent::SideOpened {
                request,
                opened: Err("failed to open".into()),
            }),
        );
        if request != id {
            assert_eq!(harness.app.chat_widget.composer_text(), "new draft");
        }
    }
    assert_eq!(
        harness.app.chat_widget.composer_text(),
        "/side !keep literal\nnew draft"
    );
    assert!(harness.server.requests().is_empty());
}

#[test]
fn no_side_conversation_opens_while_a_review_runs() {
    let mut harness = Harness::start_timed(
        vec![
            (assistant_events("Hi."), Duration::ZERO),
            (assistant_events("{}"), Duration::from_secs(30)),
        ],
        true,
        TranscriptMode::Terminal,
    );
    harness.answered("Hello.", "Hi.");
    harness.type_and_submit("/review look at the tests");
    harness.pump_until("the review to sample", |harness| {
        harness.server.requests().len() == 2
    });
    harness.type_and_submit("/side Quick one?");
    harness.pump_until_screen_shows("'/side' is unavailable while a review runs");
    assert_eq!(harness.app.chat_widget.composer_text(), "/side Quick one?");
    harness.key(KeyCode::Esc);
}

#[test]
fn in_fullscreen_the_side_conversation_is_a_pane_the_leader_and_pointer_focus() {
    let mut harness = Harness::owned(vec![assistant_events("Hi."), assistant_events("Four.")]);
    let parent = harness.answered("Hello.", "Hi.");
    harness.type_and_submit("/side What is 2 + 2?");
    harness.pump_until_screen_shows("Four.");
    harness.pump_until_turn_ends();
    let side = harness.session();
    harness.settle_sidebar();
    harness.disable_composer_stars_for_snapshot();
    let screen = harness.pump_until_screen_shows("Side conversation · fixture-model");
    insta::assert_snapshot!("side_pane_beside_the_transcript", harness.snapshot_screen());
    let layout = harness.app.workspace.last_layout().unwrap();
    assert_eq!(layout.strip.unwrap().y, 0);
    assert_eq!(layout.passive.unwrap().y, 0);
    assert_eq!(layout.focused.y, 1);
    assert!(screen.contains("Hi."), "{screen}");
    let divider = harness
        .app
        .workspace
        .last_layout()
        .unwrap()
        .divider
        .unwrap();
    assert_eq!(divider.x, 63, "the side pane takes its narrowest width");

    // Ctrl+X shows its keys; ← focuses the main conversation.
    harness.key_with(KeyCode::Char('x'), KeyModifiers::CONTROL);
    harness.pump_until_screen_shows("main conversation");
    insta::assert_snapshot!("leader_keys_over_the_side_pane", harness.snapshot_screen());
    harness.click(5, 5);
    harness.pump_until("the leader menu to dismiss", |h| {
        h.app
            .workspace
            .last_layout()
            .is_some_and(|layout| layout.hud.is_none())
    });
    assert_eq!(harness.session(), side);
    harness.key_with(KeyCode::Char('x'), KeyModifiers::CONTROL);
    harness.pump_until_screen_shows("esc cancel");
    harness.click_on("esc cancel");
    assert_eq!(harness.session(), side);
    harness.key_with(KeyCode::Char('x'), KeyModifiers::CONTROL);
    harness.pump_until_screen_shows("main conversation");
    harness.click_on("main conversation");
    harness.pump_until("the main conversation to have the focus", |h| {
        h.session() == parent
    });
    assert_eq!(harness.session(), parent);
    assert!(harness.screen().contains("Four."), "the side pane stays");

    // A wider screen allows the side pane to grow while retaining the main transcript.
    harness
        .tui
        .terminal
        .backend_mut()
        .resize(120, super::HEIGHT);
    harness.app.draw(&mut harness.tui).unwrap();
    harness.leader(KeyCode::Char('<'));
    harness.pump_until("the divider to move", |harness| {
        harness
            .app
            .workspace
            .last_layout()
            .and_then(|layout| layout.divider)
            .is_some_and(|divider| divider.x == 75)
    });

    // A click in the side pane focuses it.
    harness.click(90, 10);
    harness.pump_until("the side conversation to have the focus", |harness| {
        harness.app.bridge.session_id() == Some(side)
    });
    harness.leader(KeyCode::Char('z'));
    harness.pump_until("the side pane to fill the screen", |harness| {
        harness
            .app
            .workspace
            .last_layout()
            .is_some_and(|layout| layout.divider.is_none())
    });
    harness.leader(KeyCode::Char('x'));
    harness.wait_for_side_to_close();
    assert_eq!(harness.session(), parent);
    assert!(!harness.screen().contains("Main conversation"));
}

#[test]
fn reviewing_a_side_tab_close_keeps_its_focus_and_draft_when_cancelled() {
    let mut h = Harness::owned(vec![assistant_events("Ready."), assistant_events("Done.")]);
    h.answered("Main thread", "Ready.");
    h.type_and_submit("/side A side question");
    h.pump_until_screen_shows("Done.");
    h.pump_until_turn_ends();
    h.settle_sidebar();
    let side = h.session();
    h.key(KeyCode::Char('x'));
    h.leader(KeyCode::Char('w'));
    let frame = h.pump_until_screen_shows("Cancel");
    let sidebar = |line: &str| {
        line.split_once('│')
            .map(|(_, right)| right.trim().to_owned())
    };
    assert_eq!(sidebar(frame.lines().next().unwrap()).as_deref(), Some(""));
    let content = frame
        .lines()
        .filter_map(sidebar)
        .collect::<Vec<_>>()
        .join(" ");
    assert!(content.contains("discard unsent input"), "{frame}");
    assert!(
        content.contains("› Cancel") && content.contains("esc cancel"),
        "{frame}"
    );
    h.key(KeyCode::Esc);
    h.pump_until_screen_shows("Done.");
    assert_eq!(h.session(), side);
    assert_eq!(h.app.chat_widget.composer_text(), "x");
    h.leader(KeyCode::Char('w'));
    let frame = h.pump_until_screen_shows("Cancel");
    let (row, line) = frame
        .lines()
        .enumerate()
        .find(|(_, line)| sidebar(line).as_deref() == Some("Close"))
        .unwrap();
    let close_column = line.find(" Close").unwrap();
    h.click(line[..close_column].chars().count() as u16 + 2, row as u16);
    h.pump_until("the temporary tab to close", |h| {
        h.app.active_sidebar_chat().is_none()
    });
}

#[test]
fn the_leader_closes_only_the_side_view_and_the_main_agent_can_continue() {
    let mut harness = Harness::start(vec![
        assistant_events("Main answer."),
        assistant_events("Side answer."),
        assistant_events("Main continued."),
    ]);
    let parent = harness.answered("Main question", "Main answer.");
    harness.type_and_submit("/btw Side question");
    harness.pump_until_screen_shows("Side answer.");
    harness.pump_until_turn_ends();
    assert_ne!(harness.session(), parent);
    // Ctrl-C belongs to the transcript's copy and cancel keys; the side
    // conversation closes on `hide_pane`.
    harness.key_with(KeyCode::Char('c'), KeyModifiers::CONTROL);
    assert_ne!(
        harness.session(),
        parent,
        "Ctrl-C leaves the side view open"
    );
    harness.leader(KeyCode::Char('x'));
    harness.wait_for_side_to_close();
    assert_eq!(harness.session(), parent);
    assert_eq!(harness.answered("Continue main", "Main continued."), parent);
}

#[test]
fn rename_and_archive_target_the_saved_side_even_while_it_is_running() {
    let mut h = Harness::start(vec![
        assistant_events("Main answer."),
        [
            hanafubuki_agent::test_support::HOLD.as_bytes(),
            &assistant_events("Side answer."),
        ]
        .concat(),
    ]);
    let parent = h.answered("Parent", "Main answer.");
    h.app.new_side_chat(&mut h.tui, true);
    h.pump_until("saved side", |h| h.app.active_sidebar_chat().is_some());
    let id = h.session();
    h.type_and_submit("Side work");
    h.pump_until("side request", |h| h.server.requests().len() == 2);
    h.type_and_submit("/rename Side title");
    assert!(h.app.chat_widget.composer_is_empty());
    h.pump_until_screen_shows("Session renamed to");
    let agent = h.runtime.slot().agent().unwrap();
    assert_eq!(
        agent.snapshot(id).unwrap().title.unwrap().value,
        "Side title"
    );
    h.type_and_submit("/archive");
    h.confirm("Archive this session?");
    h.wait_for_side_to_close();
    assert_eq!(h.session(), parent);
    assert_eq!(
        agent.open_session(id, 1).unwrap().runtime.lifecycle,
        hanafubuki_agent::AgentSessionLifecycle::Archived
    );
    let main = agent.snapshot(parent).unwrap();
    assert_eq!(
        main.lifecycle,
        hanafubuki_agent::AgentSessionLifecycle::Available
    );
    assert_ne!(main.title.unwrap().value, "Side title");
}

#[test]
fn a_new_question_parks_the_previous_draft_even_when_hidden_or_behind_the_chooser() {
    let mut h = Harness::owned(vec![
        assistant_events("Ready."),
        assistant_events("One."),
        assistant_events("Two."),
        assistant_events("Three."),
    ]);
    let parent = h.answered("Parent", "Ready.");
    let first = h.exchange("/side First question", "One.");
    h.app.chat_widget.set_composer_text("first draft".into());
    h.app.hide_sidebar(&mut h.tui);
    assert_eq!(h.session(), parent);
    let second = h.exchange("/btw Second question", "Two.");
    assert_ne!(first, second);
    assert!(!h.app.workspace.sidebar.hidden);
    h.app.chat_widget.set_composer_text("second draft".into());
    h.app.open_sidebar(&mut h.tui);
    h.leader(KeyCode::Left);
    h.pump_until("main focus", |h| {
        h.session() == parent && !h.app.workspace.sidebar.owns_input()
    });
    let third = h.exchange("/side Third question", "Three.");
    assert!(![parent, first, second].contains(&third));
    assert_eq!(h.app.active_sidebar_chat(), Some(third));
    assert!(h.app.workspace.second_focused());
    assert_eq!(h.app.sidebar_chats().len(), 3);
    h.app.close_side_tab(&mut h.tui, third, false);
    h.wait_for_side_to_close();
    for (id, draft) in [(first, "first draft"), (second, "second draft")] {
        h.app.select_side_chat(&mut h.tui, id);
        assert_eq!(h.app.chat_widget.composer_text(), draft);
    }
    assert_eq!(h.server.requests().len(), 4);
}

#[test]
fn navigation_before_a_side_reply_returns_the_question_without_sending_it() {
    let mut h = Harness::owned(vec![assistant_events("Ready.")]);
    let parent = h.answered("Parent", "Ready.");
    h.app.workspace_event(
        &mut h.tui,
        crate::app::WorkspaceEvent::OpenSide(Some("Hold this question".into())),
    );
    h.app.open_sidebar(&mut h.tui);
    h.pump_until("the question returned", |h| {
        h.app.chat_widget.composer_text() == "/side Hold this question"
    });
    assert_eq!(h.session(), parent);
    assert!(h.app.workspace.sidebar.owns_input());
    assert!(h.app.sidebar_chats().is_empty());
    assert_eq!(h.server.requests().len(), 1);
}

#[test]
fn side_close_with_a_parked_draft_asks_and_never_adds_a_main_result() {
    let mut h = Harness::owned(vec![assistant_events("Ready."), assistant_events("Done.")]);
    h.tui.terminal.backend_mut().resize(79, 24);
    let parent = h.answered("Parent", "Ready.");
    let before = h.transcript();
    let side = h.exchange("/btw Narrow", "Done.");
    assert_ne!(side, parent);
    h.app.chat_widget.set_composer_text("a side draft".into());
    h.leader(KeyCode::Left);
    h.pump_until("main focused", |h| h.session() == parent);
    h.type_and_submit("/side close");
    h.pump_until_screen_shows("discard unsent input");
    h.key(KeyCode::Esc);
    h.leader(KeyCode::Right);
    h.pump_until("side still there", |h| h.session() == side);
    assert_eq!(h.app.chat_widget.composer_text(), "a side draft");
    h.leader(KeyCode::Left);
    h.type_and_submit("/side close");
    h.confirm("Close this side conversation?");
    h.wait_for_side_to_close();
    assert_eq!(h.session(), parent);
    assert_eq!(h.transcript(), before);
}

#[test]
fn a_failed_close_keeps_the_side_chat_and_its_input() {
    let mut h = Harness::owned(vec![assistant_events("Ready."), assistant_events("Done.")]);
    h.answered("Parent", "Ready.");
    let side = h.exchange("/side A question", "Done.");
    h.app.chat_widget.set_composer_text("a draft".into());
    h.app.workspace_event(
        &mut h.tui,
        crate::app::WorkspaceEvent::SideClosed {
            side,
            archive: false,
            closed: Err("close refused".into()),
        },
    );
    h.pump_until_screen_shows("close refused");
    assert_eq!(h.app.active_sidebar_chat(), Some(side));
    assert_eq!(h.app.chat_widget.composer_text(), "a draft");
}
