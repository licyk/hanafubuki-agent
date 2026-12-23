//! `/theme`, `/statusline` and `/title` end to end over the standalone
//! Agent: what a command's arguments change for the run, what a setup
//! view, a page of the settings center, saves into `config.toml`, and the
//! title the app writes.

use hanafubuki_agent::test_support::assistant_events;
use ratatui::crossterm::event::{KeyCode, KeyModifiers, MouseEvent, MouseEventKind};

use super::Harness;
use crate::app_event::AppEvent;
use crate::transcript_mode::TranscriptMode;

#[test]
fn statusline_arguments_apply_to_the_run_and_the_setup_saves() {
    let mut harness = Harness::owned(vec![assistant_events("The answer is 42.")]);
    harness.pump_until_screen_shows("fixture-model · /project");

    harness.type_and_submit("/statusline model --no-colors");
    harness.pump_until_screen_shows("Updated for this session; it is not saved.");
    harness.key(KeyCode::Esc);
    harness.app.draw(&mut harness.tui).unwrap();
    let bottom = harness.bottom_rows(2);
    // Left opens the command center from the empty composer, which the
    // footer says after the status line.
    assert_eq!(
        bottom.trim(),
        "fixture-model\n  ← for agents · ? for shortcuts · ctrl-/ for side",
        "{bottom}"
    );
    assert!(!harness.config_file().contains("statusLine"));

    harness.type_and_submit("/statusline nonsense");
    harness.pump_until_screen_shows("Unknown status-line item 'nonsense'");

    // The editor lists the items shown first, then the others: `model` is
    // turned off and `current-dir`, the seventh, on.
    harness.type_and_submit("/statusline");
    harness.pump_until_screen_shows("Configure Status Line");
    harness.key(KeyCode::Char(' '));
    for _ in 0..6 {
        harness.key(KeyCode::Down);
    }
    harness.key(KeyCode::Char(' '));
    harness.key(KeyCode::Enter);
    harness.leave_settings();
    harness.pump_until_screen_shows("Status line updated.");
    harness.key(KeyCode::Esc);
    harness.app.draw(&mut harness.tui).unwrap();
    let config = harness.config_file();
    assert!(
        config.contains("statusLine = [\"current-dir\"]"),
        "{config}"
    );
    assert!(config.contains("statusLineColors = false"), "{config}");
    assert_eq!(
        harness.bottom_rows(2).trim(),
        "/project\n  ← for agents · ? for shortcuts · ctrl-/ for side"
    );
}

#[test]
fn the_status_line_follows_the_session() {
    let mut harness = Harness::owned(vec![assistant_events("The answer is 42.")]);
    harness.pump_until_screen_shows("fixture-model");
    harness.type_and_submit("/statusline session-id used-tokens");
    harness.pump_until_screen_shows("Updated for this session");
    harness.type_and_submit("hello");
    harness.pump_until_turn_ends();
    harness.pump_until("the status line to show the session", |harness| {
        harness.bottom_rows(2).contains("used")
    });
    let session_id = harness.app.bridge.session_id().unwrap().to_string();
    let bottom = harness.bottom_rows(2);
    assert!(bottom.contains(&session_id), "{bottom}");
}

#[test]
fn title_sets_the_terminal_title_for_the_run_and_clear_gives_it_back() {
    let mut harness = Harness::owned(Vec::new());
    harness.pump_until_screen_shows("fixture-model");
    // The default title has nothing to show before the session has a
    // title or a turn runs, but the project's name.
    assert_eq!(harness.app.terminal_title.written(), Some("project"));

    harness.type_and_submit("/title app-name model");
    harness.pump_until_screen_shows("Updated for this session; it is not saved.");
    assert_eq!(
        harness.app.terminal_title.written(),
        Some("hanafubuki-agent | fixture-model")
    );
    harness.type_and_submit("/title --clear");
    harness.pump_until("the title to be given back", |harness| {
        harness.app.terminal_title.written().is_none()
    });
    assert!(!harness.config_file().contains("terminalTitle"));

    harness.type_and_submit("/title");
    harness.pump_until_screen_shows("Configure Terminal Title");
    harness.key(KeyCode::Char(' '));
    harness.key(KeyCode::Enter);
    harness.leave_settings();
    harness.pump_until_screen_shows("Terminal title updated.");
    assert!(harness
        .config_file()
        .contains("terminalTitle = [\"app-name\"]"));
    assert_eq!(
        harness.app.terminal_title.written(),
        Some("hanafubuki-agent")
    );
}

#[test]
fn theme_saves_the_theme_picked() {
    let mut harness = Harness::owned(Vec::new());
    harness.pump_until_screen_shows("fixture-model");
    harness.type_and_submit("/theme");
    harness.pump_until_screen_shows("Select Syntax Theme");
    for character in "nord".chars() {
        harness.key(KeyCode::Char(character));
    }
    harness.key(KeyCode::Enter);
    harness.leave_settings();
    harness.pump_until_screen_shows("Theme set to nord.");
    assert!(harness.config_file().contains("theme = \"nord\""));
}

/// The status line's colour stage is a page of its own in the center's
/// breadcrumbs: the command's title goes back to its page, Settings to the
/// tabs, and the list page takes the wheel.
#[test]
fn the_colour_stage_is_a_breadcrumb_page_and_the_list_takes_the_wheel() {
    for mode in [TranscriptMode::Terminal, TranscriptMode::Owned] {
        let mut harness = Harness::start_with(Vec::new(), true, mode);
        harness.pump_until_screen_shows("fixture-model");
        harness.type_and_submit("/statusline");
        harness.pump_until_screen_shows("Settings › Status line");
        // The wheel over the list moves the highlight three rows a step
        // and asks for the frame itself: no pointer motion follows.
        let (row, column) = harness.find("Current model name");
        let wheel = AppEvent::Mouse(MouseEvent {
            kind: MouseEventKind::ScrollDown,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        });
        assert!(harness.app.handle_event(&mut harness.tui, wheel));
        assert!(
            harness.app.next_frame.is_some(),
            "the wheel over the status line's list requests a frame"
        );
        harness.app.draw(&mut harness.tui).unwrap();
        let screen = harness.screen();
        assert!(
            !screen.contains("› [x] model "),
            "the highlight moved off the first row: {screen}"
        );

        // `c` opens the colour page, a breadcrumb of its own.
        harness.key(KeyCode::Char('c'));
        let screen = harness.pump_until_screen_shows("Settings › Status line › Status line colour");
        assert!(
            screen.contains("██"),
            "each colour shows its swatch: {screen}"
        );
        // The command's title is a link back to the list: the view's Esc.
        let (row, column) = harness.find("Status line");
        harness.click(column + 1, row);
        harness.pump_until_screen_shows("Settings › Status line");
        assert!(
            harness.app.chat_widget.has_command_view("statusline"),
            "the editor stays open on its list"
        );
        // Settings returns to the tabs, closing the editor without saving.
        let (row, column) = harness.find("Settings");
        harness.click(column + 1, row);
        harness.pump_until("the tabs to come back", |harness| {
            !harness.app.chat_widget.has_command_view("statusline")
                && harness.screen().contains("esc close")
        });
        assert!(!harness.screen().contains("Status line colour"));
    }
}

#[test]
fn plan_mode_shows_the_plan_status_line_item_only_when_enabled() {
    let mut harness = Harness::start(Vec::new());
    harness.pump_until_screen_shows("fixture-model");
    harness.type_and_submit("/statusline model plan --no-colors");
    harness.pump_until_screen_shows("Updated for this session; it is not saved.");
    harness.key(KeyCode::Esc);
    let line = harness
        .app
        .chat_widget
        .appearance()
        .status_line()
        .map(|line| line.to_string())
        .unwrap_or_default();
    assert!(
        line.contains("fixture-model") && !line.contains("plan"),
        "{line}"
    );

    harness.type_and_submit("/plan");
    harness.pump_until_screen_shows("Plan mode enabled");
    harness.pump_until("the status line to show plan", |harness| {
        harness
            .app
            .chat_widget
            .appearance()
            .status_line()
            .is_some_and(|line| line.to_string().contains("plan"))
    });

    // `/mode` back to default hides the item again.
    harness.type_and_submit("/mode");
    harness.pump_until_screen_shows("Select Mode");
    harness.key(KeyCode::Up);
    harness.key(KeyCode::Enter);
    harness.pump_until_screen_shows("Mode set to default");
    harness.pump_until("the plan item to go", |harness| {
        !harness
            .app
            .chat_widget
            .appearance()
            .status_line()
            .is_some_and(|line| line.to_string().contains("plan"))
    });
    let line = harness
        .app
        .chat_widget
        .appearance()
        .status_line()
        .map(|line| line.to_string())
        .unwrap_or_default();
    assert!(line.contains("fixture-model"), "{line}");
}
