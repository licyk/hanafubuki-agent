//! The command center end to end over the standalone Agent: Left on an
//! empty composer opens it in both presentations; it lists the sessions
//! without a parent, a subagent's status rolled up into its parent's, and
//! acts on them: open, search, rename, archive and restore, delete (both
//! confirmed), fork, new; `g` is kept in `tui.agentsGrouping`. It follows
//! the sessions while open, with no key pressed; the details pane opens a
//! child; pins and hidden sessions are kept in `tui-state.json`; the
//! pointer selects and opens.

use std::time::Duration;

use hanafubuki_agent::test_support::{assistant_events, tool_calls_events};
use hanafubuki_agent::{AgentSessionLifecycle, AgentSessionListRequest};
use ratatui::crossterm::event::KeyCode;
use serde_json::Value;

use super::subagents::spawn_and_wait;
use super::{command_arguments, Harness};
use crate::app::WorkspaceEvent;
use crate::app_event::AppEvent;

const TITLE: &str = "Agent command center";
/// The list's columns at the harness's width, beside the details pane.
const LIST_WIDTH: usize = 58;

impl Harness {
    fn top_level(&self, lifecycle: AgentSessionLifecycle) -> usize {
        let agent = self.runtime.slot().agent().unwrap();
        agent
            .list_sessions_page(AgentSessionListRequest {
                lifecycle,
                ..AgentSessionListRequest::default()
            })
            .unwrap()
            .sessions
            .len()
    }

    /// Moves the center's selection to the row that shows `text`.
    fn select_row(&mut self, text: &str) {
        for _ in 0..10 {
            self.pump_until("the sessions to be read", |harness| {
                !harness.screen().contains("Loading…")
            });
            let screen = self.screen();
            if screen
                .lines()
                .any(|line| line.trim_start().starts_with('›') && line.contains(text))
            {
                return;
            }
            self.key(KeyCode::Down);
        }
        panic!("no row shows {text:?}:\n{}", self.screen());
    }

    fn open_agents(&mut self) {
        self.key(KeyCode::Left);
        self.pump_until_screen_shows(TITLE);
        self.pump_until("the sessions to be read", |harness| {
            !harness.screen().contains("Loading…")
        });
    }

    /// The center's session rows, as drawn in the list (left of the
    /// details pane).
    fn center_rows(&self) -> Vec<String> {
        self.screen()
            .lines()
            .map(|line| line.chars().take(LIST_WIDTH).collect::<String>())
            .filter(|line| {
                let line = line.trim_start().trim_start_matches('›').trim_start();
                line.starts_with(['●', '○', '!'])
            })
            .collect()
    }

    /// `tui-state.json`, once written.
    fn tui_state(&self) -> Option<Value> {
        let path = self.home.path().join("data").join("tui-state.json");
        let text = std::fs::read_to_string(path).ok()?;
        serde_json::from_str(&text).ok()
    }
}

#[test]
fn left_on_an_empty_composer_opens_the_command_center_in_both_presentations() {
    for mut harness in [Harness::start(Vec::new()), Harness::owned(Vec::new())] {
        harness.pump_until_screen_shows("← for agents");
        // A draft keeps Left for the cursor.
        harness.key(KeyCode::Char('x'));
        harness.key(KeyCode::Left);
        harness.app.draw(&mut harness.tui).unwrap();
        assert!(!harness.screen().contains(TITLE));
        harness.key(KeyCode::Backspace);
        harness.key(KeyCode::Right);
        harness.key(KeyCode::Backspace);

        harness.open_agents();
        harness.pump_until_screen_shows("No sessions yet.");
        harness.key(KeyCode::Char('?'));
        let help = harness.pump_until_screen_shows("Command center shortcuts");
        assert!(help.contains("esc close help"), "{help}");
        harness.key_with(
            KeyCode::Char('x'),
            ratatui::crossterm::event::KeyModifiers::CONTROL,
        );
        harness.key(KeyCode::Right);
        harness.key(KeyCode::Esc);
        harness.pump_until_screen_shows("No sessions yet.");
        harness.key(KeyCode::Esc);
        harness.pump_until("the center to close", |harness| {
            !harness.screen().contains(TITLE)
        });
    }
}

#[test]
fn an_open_command_center_adopts_the_grouping_returned_by_a_save() {
    let mut harness = Harness::start(Vec::new());
    harness.open_agents();
    harness.pump_until_screen_shows("Group: Project");
    let mut preferences = harness.app.chat_widget.preferences().clone();
    preferences.agents_grouping = hanafubuki_agent_settings_types::AgentAgentsGrouping::Directory;
    harness
        .app
        .tui_settings_written(String::new(), Ok(preferences), false);
    harness.pump_until_screen_shows("Group: Directory");
}

#[test]
fn the_command_center_lists_root_sessions_and_acts_on_them() {
    let mut harness = Harness::start(vec![
        assistant_events("Hi."),
        spawn_and_wait("Count the files."),
        assistant_events("Twelve files."),
        assistant_events("There are twelve."),
    ]);
    let first = harness.answered("Hello.", "Hi.");
    harness.type_and_submit("/new");
    harness.pump_until("no session to be shown", |harness| {
        harness.app.bridge.session_id().is_none()
    });
    let parent = harness.answered("Delegate the count.", "There are twelve.");

    // The sessions without a parent, the shown one selected; the subagent
    // is no row of its own.
    harness.open_agents();
    let rows = harness.center_rows();
    assert_eq!(rows.len(), 2, "{}", harness.screen());
    assert!(rows[0].contains("› ") && rows[0].contains("Delegate the count. (shown)"));
    assert!(harness.screen().contains("Ready 2"), "{}", harness.screen());
    assert!(rows[1].contains("Hello."));
    assert!(!harness.screen().contains("counter"));

    // The filters: Working has none, Ready both.
    harness.key(KeyCode::Char('3'));
    harness.pump_until_screen_shows("No sessions match.");
    harness.key(KeyCode::Char('4'));
    harness.pump_until("both under Ready", |harness| {
        harness.center_rows().len() == 2
    });
    harness.key(KeyCode::Char('1'));

    // A search by title.
    harness.key(KeyCode::Char('/'));
    for character in "Hel".chars() {
        harness.key(KeyCode::Char(character));
    }
    harness.pump_until("the search", |harness| harness.center_rows().len() == 1);
    harness.key(KeyCode::Esc);
    harness.pump_until("the whole list", |harness| harness.center_rows().len() == 2);

    // A rename of a session not shown.
    harness.select_row("Hello.");
    harness.key(KeyCode::Char('r'));
    for _ in 0.."Hello.".len() {
        harness.key(KeyCode::Backspace);
    }
    for character in "Greeting".chars() {
        harness.key(KeyCode::Char(character));
    }
    harness.key(KeyCode::Enter);
    harness.pump_until_screen_shows("Session renamed");
    harness.pump_until_screen_shows("Greeting");

    // Archived after its confirmation, restored under Archived.
    harness.select_row("Greeting");
    harness.key(KeyCode::Char('a'));
    harness.pump_until_screen_shows("Archive “Greeting”?");
    harness.key(KeyCode::Down);
    harness.key(KeyCode::Enter);
    harness.pump_until_screen_shows("Session archived");
    assert_eq!(harness.top_level(AgentSessionLifecycle::Archived), 1);
    harness.key(KeyCode::Char('6'));
    harness.pump_until_screen_shows("Greeting");
    harness.key(KeyCode::Enter);
    harness.pump_until_screen_shows("Session restored");
    assert_eq!(harness.top_level(AgentSessionLifecycle::Archived), 0);

    // The session shown is not deleted from here; another is, once
    // confirmed.
    harness.key(KeyCode::Char('1'));
    harness.select_row("(shown)");
    harness.key(KeyCode::Backspace);
    harness.pump_until_screen_shows("Use /delete for the session shown.");
    harness.select_row("Greeting");
    harness.key(KeyCode::Backspace);
    harness.pump_until_screen_shows("Permanently delete “Greeting”?");
    harness.key(KeyCode::Down);
    harness.key(KeyCode::Enter);
    harness.pump_until_screen_shows("Session deleted");
    assert_eq!(harness.top_level(AgentSessionLifecycle::Available), 1);
    let agent = harness.runtime.slot().agent().unwrap();
    assert!(agent.snapshot(first).is_err(), "the session is gone");

    // The grouping is kept, quietly.
    harness.key(KeyCode::Char('g'));
    harness.pump_until_screen_shows("Group: Directory");
    let config = harness.home.path().join("config.toml");
    harness.pump_until("the grouping to be written", |_| {
        std::fs::read_to_string(&config)
            .unwrap()
            .contains("agentsGrouping = \"directory\"")
    });

    // A fork of the session is shown in its place.
    harness.select_row("Delegate the count.");
    harness.key(KeyCode::Char('f'));
    harness.pump_until("the fork to be shown", |harness| {
        harness
            .app
            .bridge
            .session_id()
            .is_some_and(|shown| shown != parent)
    });
    assert_eq!(harness.top_level(AgentSessionLifecycle::Available), 2);

    // A new session: none until the next message. The center opens on the
    // grouping kept.
    harness.open_agents();
    harness.pump_until_screen_shows("Group: Directory");
    harness.key(KeyCode::Char('n'));
    harness.pump_until("no session to be shown", |harness| {
        harness.app.bridge.session_id().is_none()
    });

    // Enter (or Right) shows the session selected in place of the one shown.
    harness.open_agents();
    harness.select_row("Delegate the count.");
    harness.key(KeyCode::Right);
    harness.pump_until("the session to be shown", |harness| {
        harness.app.bridge.session_id().is_some()
    });
    assert!(!harness.screen().contains(TITLE));
}

#[test]
fn a_subagent_waiting_on_an_approval_puts_its_parent_under_needs_you() {
    let mut harness = Harness::start(vec![
        spawn_and_wait("Run the command."),
        tool_calls_events(&[(
            "call-child",
            "exec_command",
            &command_arguments("echo child-output"),
        )]),
        assistant_events("The command printed child-output."),
        assistant_events("The subagent ran it."),
    ]);
    harness.type_and_submit("Delegate the command.");
    harness.pump_until_screen_shows("Subagent counter: Run");

    let event = AppEvent::Workspace(WorkspaceEvent::OpenAgents);
    assert!(harness.app.handle_event(&mut harness.tui, event));
    harness.pump_until_screen_shows(TITLE);
    // The watch sees the approval the subagent waits on.
    let screen = harness.pump_until_screen_shows("Needs you 1");
    assert_eq!(harness.center_rows().len(), 1, "{screen}");
    let screen = harness.pump_until_screen_shows("Waiting for approval");
    assert!(screen.contains("Subagent: counter"), "{screen}");

    harness.key(KeyCode::Esc);
    harness.pump_until_screen_shows("Subagent counter: Run");
    harness.key(KeyCode::Char('y'));
    harness.pump_until_screen_shows("The subagent ran it.");
    harness.pump_until_turn_ends();
}

#[test]
fn the_center_follows_a_turn_with_no_key_pressed() {
    let mut harness = Harness::start_timed(
        vec![(
            assistant_events("Done at last."),
            Duration::from_millis(1500),
        )],
        true,
        crate::transcript_mode::TranscriptMode::Terminal,
    );
    harness.type_and_submit("Take your time.");
    harness.pump_until("the turn to run", |harness| {
        harness.app.chat_widget.is_task_running()
    });
    let event = AppEvent::Workspace(WorkspaceEvent::OpenAgents);
    assert!(harness.app.handle_event(&mut harness.tui, event));
    harness.pump_until_screen_shows("Working 1");
    // The turn ends: the center says so by itself, and reads its answer.
    harness.pump_until_screen_shows("Ready 1");
    harness.pump_until_screen_shows("Done at last.");
    harness.key(KeyCode::Esc);
    harness.pump_until_turn_ends();
}

#[test]
fn a_child_opens_from_the_details_and_marks_are_kept_in_the_state_file() {
    let mut harness = Harness::start(vec![
        spawn_and_wait("Count the files."),
        assistant_events("Twelve files."),
        assistant_events("There are twelve."),
    ]);
    let parent = harness.answered("Delegate the count.", "There are twelve.");
    // The session shown was seen when the center opened.
    harness.open_agents();
    harness.pump_until("the session to be seen", |harness| {
        harness
            .tui_state()
            .is_some_and(|state| state["agents"]["seen"][parent.value().to_string()].is_u64())
    });

    // `p` pins it, kept in the file; the center shows it under Pinned.
    harness.key(KeyCode::Char('p'));
    harness.pump_until_screen_shows("Pinned  1");
    harness.pump_until("the pin to be written", |harness| {
        harness
            .tui_state()
            .is_some_and(|state| state["agents"]["pinned"][0] == parent.value())
    });

    // The details list the subagent; `c` selects it and Enter opens it
    // beside its parent.
    harness.pump_until_screen_shows("Subagents and reviews  1");
    harness.key(KeyCode::Char('c'));
    harness.pump_until_screen_shows("back to the sessions");
    harness.key(KeyCode::Enter);
    harness.pump_until_screen_shows("Subagent counter · from Delegate the count.");
    assert!(!harness.screen().contains(TITLE));
}

#[test]
fn the_pointer_selects_and_opens_a_session_in_both_presentations() {
    for mode in [
        crate::transcript_mode::TranscriptMode::Terminal,
        crate::transcript_mode::TranscriptMode::Owned,
    ] {
        let mut harness = Harness::start_with(
            vec![assistant_events("Hi."), assistant_events("Bye.")],
            true,
            mode,
        );
        let first = harness.answered("Hello.", "Hi.");
        harness.type_and_submit("/new");
        harness.pump_until("no session to be shown", |harness| {
            harness.app.bridge.session_id().is_none()
        });
        harness.answered("Goodbye.", "Bye.");
        harness.open_agents();
        let screen = harness.screen();
        let (line, text) = screen
            .lines()
            .enumerate()
            .find(|(_, text)| text.contains("Hello."))
            .unwrap();
        let column = u16::try_from(text.find("Hello.").unwrap()).unwrap();
        let line = u16::try_from(line).unwrap();
        harness.click(column, line);
        harness.pump_until("the row to be selected", |harness| {
            harness
                .center_rows()
                .iter()
                .any(|row| row.contains("› ") && row.contains("Hello."))
        });
        harness.click(column, line);
        harness.pump_until("the session clicked to be shown", |harness| {
            harness.app.bridge.session_id() == Some(first)
        });
    }
}

#[test]
fn the_command_center_resume_shortcut_opens_the_existing_picker() {
    let mut harness = Harness::owned(Vec::new());
    harness.type_and_submit("/agents");
    harness.pump_until_screen_shows(TITLE);
    harness.key(KeyCode::Char('o'));
    harness.pump_until("the resume picker", |h| h.app.resume_picker.is_some());
    harness.key(KeyCode::Esc);
    harness.pump_until_screen_shows(TITLE);
}

#[test]
fn display_state_waits_for_its_own_read_before_writing_any_changes() {
    let mut harness = Harness::owned(Vec::new());
    let state = &mut harness.app.tui_state;
    assert!(!state.ready);
    state.record_mention("early".into());
    state.save_now().unwrap();
    assert!(harness.tui_state().is_none());
    let stale = AppEvent::Workspace(WorkspaceEvent::TuiStateLoaded(
        uuid::Uuid::new_v4(),
        Box::new(hanafubuki_agent_client_types::AgentInterfaceState {
            mention_usage: vec!["old connection".into()],
            ..Default::default()
        }),
    ));
    harness.app.handle_event(&mut harness.tui, stale);
    assert!(!harness.app.tui_state.ready);
    harness.pump_until("the initial interface state", |h| h.app.tui_state.ready);
    harness.app.tui_state.save_now().unwrap();
    assert_eq!(harness.app.tui_state.mention_usage, ["early"]);
    assert_eq!(harness.tui_state().unwrap()["mentionUsage"][0], "early");
}

#[test]
fn confirmed_slash_commands_are_ranked_by_name_without_arguments() {
    let mut h = Harness::owned(vec![]);
    h.pump_until("the initial interface state", |h| h.app.tui_state.ready);
    h.type_and_submit("/cwd extra-private-text");
    h.pump_until_screen_shows("Usage: /pwd");
    h.key(KeyCode::Esc);
    h.type_and_submit("/never-a-command");
    h.pump_until_screen_shows("Unrecognized command");
    h.app.tui_state.save_now().unwrap();
    let state = h.tui_state().unwrap();
    assert_eq!(state["commandUsage"], serde_json::json!(["pwd"]));
    assert!(!state.to_string().contains("extra-private-text"));
    h.app.chat_widget.set_composer_text("/".into());
    h.key(KeyCode::Tab);
    assert_eq!(h.app.chat_widget.composer_text(), "/pwd ");
}

#[test]
fn the_dock_and_session_details_keep_independent_widths_and_focus() {
    use ratatui::crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};

    let mut h = Harness::owned(vec![assistant_events("Ready.")]);
    h.tui.terminal.backend_mut().resize(220, 30);
    h.answered("A nested layout", "Ready.");
    h.open_agents();
    h.pump_until("the dock stops sliding", |h| {
        h.app.workspace.center_dock.resize.visible()
    });
    let pointer = |h: &mut Harness, column, kind| {
        h.app.handle_mouse(
            &mut h.tui,
            MouseEvent {
                row: 6,
                column,
                kind,
                modifiers: KeyModifiers::NONE,
            },
        );
        h.app.draw(&mut h.tui).unwrap();
    };
    let dock = h.app.workspace.center_dock.divider.x;
    pointer(&mut h, dock + 1, MouseEventKind::Down(MouseButton::Left));
    pointer(&mut h, 128, MouseEventKind::Up(MouseButton::Left));
    assert_eq!(h.app.workspace.center_dock.area.width, 127);
    let inside = |h: &mut Harness| {
        h.app
            .workspace
            .agents_mut()
            .unwrap()
            .divider
            .region()
            .unwrap()
            .x
    };
    let at = inside(&mut h);
    let leader = |h: &mut Harness, key| {
        h.key_with(KeyCode::Char('x'), KeyModifiers::CONTROL);
        h.key(key);
        h.app.draw(&mut h.tui).unwrap();
    };
    leader(&mut h, KeyCode::Left);
    leader(&mut h, KeyCode::Char('<'));
    assert_eq!(inside(&mut h), at - 4);
    assert_eq!(h.app.workspace.center_dock.area.width, 127);
    leader(&mut h, KeyCode::Right);
    leader(&mut h, KeyCode::Char('>'));
    assert_eq!(h.app.workspace.center_dock.area.width, 131);
    let at = inside(&mut h);
    pointer(&mut h, at + 2, MouseEventKind::Down(MouseButton::Left));
    pointer(&mut h, at + 2, MouseEventKind::Drag(MouseButton::Left));
    assert_eq!(inside(&mut h), at);
    pointer(&mut h, 178, MouseEventKind::Drag(MouseButton::Left));
    pointer(&mut h, at - 6, MouseEventKind::Up(MouseButton::Left));
    assert_eq!(inside(&mut h), at - 8);
    assert!(!h.app.workspace.is_dragging());
    h.key(KeyCode::Esc);
    h.pump_until("the center is gone", |h| !h.screen().contains(TITLE));
    h.open_agents();
    h.pump_until("the dock is restored", |h| {
        h.app.workspace.center_dock.resize.visible()
    });
    assert_eq!(h.app.workspace.center_dock.area.width, 131);
    assert_eq!(inside(&mut h), at - 8);
    h.tui.terminal.backend_mut().resize(80, 24);
    h.app.draw(&mut h.tui).unwrap();
    assert!(!h.app.workspace.agents_mut().unwrap().divider.visible());
    h.tui.terminal.backend_mut().resize(220, 30);
    h.app.draw(&mut h.tui).unwrap();
    assert_eq!(inside(&mut h), at - 8);
}

#[test]
fn thread_sources_and_the_keyboard_picker_preview_without_switching_or_replacing_the_draft() {
    use hanafubuki_agent_client_types::AgentBackgroundUpdate;
    use hanafubuki_agent_session_types::{AgentThreadOrigin, AgentTurnId};
    let mut h = Harness::owned(vec![
        assistant_events("Earlier answer."),
        assistant_events("Receiving."),
    ]);
    let source = h.answered("Earlier task.", "Earlier answer.");
    h.type_and_submit("/new");
    h.pump_until("a fresh session", |h| h.app.bridge.session_id().is_none());
    let target = h.answered("Current task.", "Receiving.");
    let delegation = |n| AgentBackgroundUpdate::ThreadMessage {
        origin: AgentThreadOrigin {
            node_id: None,
            thread_id: source,
            turn_id: AgentTurnId::new(1),
            call_id: format!("call-{n}"),
            operation_id: format!("delivery-{n}"),
        },
        sequence: n,
        queued_at: 1,
        text: format!("delegated {n}\nsecond line {n}"),
    };
    let cell = crate::history_cell::new_background_updates(vec![
        delegation(1),
        AgentBackgroundUpdate::Summary("child state".into()),
        delegation(3),
    ]);
    h.send(AppEvent::InsertHistoryCell(Box::new(cell)));
    let screen = h.screen();
    assert_eq!(screen.matches("delegated 1").count(), 1, "{screen}");
    assert!(screen.find("second line 1").unwrap() < screen.find("child state").unwrap());
    assert!(screen.find("child state").unwrap() < screen.find("delegated 3").unwrap());
    h.type_and_submit("/threads");
    h.pump_until_screen_shows("Pairing and permissions");
    h.key(KeyCode::Esc);
    for c in "kept draft".chars() {
        h.key(KeyCode::Char(c));
    }
    h.click_on("[View source]");
    h.pump_until_screen_shows("Pairing and permissions");
    h.key(KeyCode::Enter);
    h.pump_until_screen_shows("Earlier answer.");
    assert_eq!(h.app.bridge.session_id(), Some(target));
    h.key(KeyCode::Esc);
    h.pump_until_screen_shows("kept draft");
}

#[test]
fn installing_a_state_the_server_also_has_does_not_record_its_usage_again() {
    let mut harness = Harness::owned(Vec::new());
    harness.pump_until("the initial interface state", |h| h.app.tui_state.ready);
    let state = hanafubuki_agent_client_types::AgentInterfaceState {
        mention_usage: vec!["skill://one".into()],
        command_usage: vec!["model".into()],
        ..Default::default()
    };
    harness.app.tui_state.install(state.clone());
    harness.app.tui_state.save_now().unwrap();
    assert_eq!(harness.app.tui_state.mention_usage, ["skill://one"]);
    // The server's `interface.changed` broadcast after this interface's own
    // write reads the state back; installing it must not record the usage
    // again (each record writes a patch and another `interface.changed`).
    harness.app.tui_state.install(state);
    harness.app.tui_state.save_now().unwrap();
    assert_eq!(harness.app.tui_state.mention_usage, ["skill://one"]);
}

#[test]
fn agents_center_help_arrows_scroll_independently() {
    use ratatui::crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};

    let mut h = Harness::owned(vec![assistant_events("Ready.")]);
    h.tui.terminal.backend_mut().resize(160, 14);
    h.answered("Start", "Ready.");
    h.open_agents();
    h.pump_until("the dock stops sliding", |h| {
        h.app.workspace.center_dock.resize.visible()
    });
    h.key(KeyCode::Char('?'));
    h.pump_until_screen_shows("Command center shortcuts");
    for (label, kind) in [
        ("↑/↓ scroll", MouseEventKind::Down(MouseButton::Left)),
        ("↓ scroll", MouseEventKind::Up(MouseButton::Left)),
    ] {
        let (row, column) = h.find(label);
        h.send(AppEvent::Mouse(MouseEvent {
            row,
            column,
            kind,
            modifiers: KeyModifiers::NONE,
        }));
    }
    assert!(h.screen().contains("Command center shortcuts"));
    h.click_on("↓ scroll");
    h.pump_until("the title scrolls away", |h| {
        !h.screen().contains("Command center shortcuts")
    });
    h.click_on("↑/↓ scroll");
    h.pump_until_screen_shows("Command center shortcuts");
}

/// The help screen is not a modal: the dock's divider still drags and the
/// conversation beside the dock still takes a click while it shows.
#[test]
fn the_help_screen_leaves_the_dock_divider_and_the_conversation_working() {
    use ratatui::crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};

    let mut h = Harness::owned(vec![assistant_events("Ready.")]);
    h.tui.terminal.backend_mut().resize(220, 30);
    h.answered("A nested layout", "Ready.");
    h.open_agents();
    h.pump_until("the dock stops sliding", |h| {
        h.app.workspace.center_dock.resize.visible()
    });
    h.key(KeyCode::Char('?'));
    h.pump_until_screen_shows("Command center shortcuts");
    let pointer = |h: &mut Harness, column, kind| {
        h.app.handle_mouse(
            &mut h.tui,
            MouseEvent {
                row: 6,
                column,
                kind,
                modifiers: KeyModifiers::NONE,
            },
        );
        h.app.draw(&mut h.tui).unwrap();
    };
    // The dock divider still resizes the dock.
    let dock = h.app.workspace.center_dock.divider.x;
    let before = h.app.workspace.center_dock.area.width;
    pointer(&mut h, dock + 1, MouseEventKind::Down(MouseButton::Left));
    pointer(&mut h, 128, MouseEventKind::Up(MouseButton::Left));
    assert_eq!(h.app.workspace.center_dock.area.width, 127);
    assert_ne!(h.app.workspace.center_dock.area.width, before);
    // A click in the conversation beside the dock gives it the keys.
    let dock_right = h.app.workspace.center_dock.area.right();
    assert!(h.app.workspace.center_dock.focused);
    pointer(
        &mut h,
        dock_right + 10,
        MouseEventKind::Down(MouseButton::Left),
    );
    pointer(
        &mut h,
        dock_right + 10,
        MouseEventKind::Up(MouseButton::Left),
    );
    assert!(!h.app.workspace.center_dock.focused);
    // Clicking back into the dock takes the keys again, and `?` closes the
    // help as it did before.
    let dock_area = h.app.workspace.center_dock.area;
    pointer(
        &mut h,
        dock_area.x + 5,
        MouseEventKind::Down(MouseButton::Left),
    );
    pointer(
        &mut h,
        dock_area.x + 5,
        MouseEventKind::Up(MouseButton::Left),
    );
    assert!(h.app.workspace.center_dock.focused);
    h.key(KeyCode::Char('?'));
    h.app.draw(&mut h.tui).unwrap();
    assert!(!h.screen().contains("Command center shortcuts"));
}
