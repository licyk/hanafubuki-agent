//! The chooser over a real session, using the same VT100 input and render path as the CLI.

use super::Harness;
use crate::app_event::AppEvent;
use crate::transcript_mode::TranscriptMode;
use hanafubuki_agent::test_support::assistant_events;
use ratatui::crossterm::event::{KeyCode, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};

impl Harness {
    pub(super) fn settle_sidebar(&mut self) {
        self.pump_until("the sidebar to reach its full width", |h| {
            h.app.workspace.last_layout().is_some_and(|layout| {
                layout.strip.is_some()
                    && layout.strip == h.app.workspace.pane_layout(layout.screen, None, 1.0).strip
            })
        });
    }
}

fn pointer(harness: &mut Harness, column: u16, row: u16, kind: MouseEventKind) {
    harness.send(AppEvent::Mouse(MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    }));
}

fn click_text(harness: &mut Harness, label: &str) {
    harness.settle_sidebar();
    let screen = harness.pump_until_screen_shows(label);
    let (row, column) = screen
        .lines()
        .enumerate()
        .find_map(|(row, line)| {
            line.find(label)
                .map(|i| (row as u16, line[..i].chars().count() as u16))
        })
        .unwrap();
    pointer(
        harness,
        column,
        row,
        MouseEventKind::Down(MouseButton::Left),
    );
    pointer(harness, column, row, MouseEventKind::Up(MouseButton::Left));
}

#[test]
fn sidebar_returns_to_the_main_draft_before_the_first_message() {
    for (width, mouse) in [(160, true), (60, false)] {
        let mut h = Harness::owned(vec![]);
        h.tui.terminal.backend_mut().resize(width, 24);
        h.key(KeyCode::Char('a'));
        h.key_with(KeyCode::Char('x'), KeyModifiers::CONTROL);
        h.key(KeyCode::Char('s'));
        h.pump_until_screen_shows("Open in sidebar");
        h.settle_sidebar();
        assert!(h.screen().contains("Main agent"));
        h.pump_until_screen_shows("Browse");
        h.key(KeyCode::Enter);
        assert!(h.screen().contains("Open in sidebar"));
        if mouse {
            h.click_on("Main agent");
        } else {
            h.key(KeyCode::Down);
            h.key(KeyCode::Enter);
        }
        h.pump_until("the sidebar to finish hiding", |h| {
            h.app.workspace.sidebar.hidden && h.app.workspace.closing_pane.is_none()
        });
        assert_eq!(h.app.chat_widget.composer_text(), "a");
        h.key(KeyCode::Char('b'));
        h.pump_until("the main composer to accept input", |h| {
            h.app.chat_widget.composer_text() == "ab"
        });
        assert_eq!(h.app.main_session_id(), None);
    }
}

#[test]
fn sidebar_mouse_reads_workspace_files_and_keyboard_returns_to_main_draft() {
    for mode in [TranscriptMode::Owned, TranscriptMode::Terminal] {
        let mut harness = Harness::start_with(vec![assistant_events("Ready.")], true, mode);
        std::fs::write(
            harness.home.path().join("project/reader.txt"),
            "Hello from the file.",
        )
        .unwrap();
        let parent = harness.answered("Start", "Ready.");
        for c in "main draft".chars() {
            harness.key(KeyCode::Char(c))
        }
        harness.key_with(KeyCode::Char('x'), KeyModifiers::CONTROL);
        harness.key(KeyCode::Char('s'));
        harness.pump_until_screen_shows("Open in sidebar");
        click_text(&mut harness, "? help");
        let help = harness.pump_until_screen_shows("Sidebar help");
        assert!(help.contains("esc close help"), "{help}");
        harness.key(KeyCode::End);
        harness.pump_until_screen_shows("100%");
        harness.key(KeyCode::Esc);
        click_text(&mut harness, "Browse ");
        click_text(&mut harness, "reader.txt");
        harness.pump_until_screen_shows("Hello from the file.");
        harness.settle_sidebar();
        harness.click_on("›");
        harness.pump_until("the sidebar to finish hiding", |h| {
            h.app.workspace.sidebar.hidden && h.app.workspace.closing_pane.is_none()
        });
        assert_eq!(harness.app.chat_widget.composer_text(), "main draft");
        harness.click_on("‹");
        harness.pump_until_screen_shows("Hello from the file.");
        harness.key(KeyCode::Char('?'));
        harness.pump_until_screen_shows("Sidebar help");
        harness.key(KeyCode::Esc);
        harness.pump_until_screen_shows("Hello from the file.");
        harness.key(KeyCode::Char('/'));
        harness.key(KeyCode::Char('?'));
        assert!(harness.app.overlay.is_none());
        harness.key(KeyCode::Esc);
        harness.key(KeyCode::Esc);
        harness.pump_until_screen_shows("Open in sidebar");
        harness.key_with(KeyCode::Char('x'), KeyModifiers::CONTROL);
        harness.key(KeyCode::Char('x'));
        harness.pump_until("the chooser closed with the main draft intact", |h| {
            !h.app.workspace.sidebar.showing_panel()
                && h.app.chat_widget.composer_text() == "main draft"
        });
        assert_eq!(harness.app.bridge.session_id(), Some(parent));
        assert_eq!(harness.server.requests().len(), 1);
    }
}

#[test]
fn restoring_a_hidden_chat_returns_to_its_session_and_draft() {
    let mut h = Harness::owned(vec![
        assistant_events("Ready."),
        assistant_events("Side answer."),
    ]);
    let main = h.answered("Start", "Ready.");
    assert!(!h.screen().contains('‹'));
    h.type_and_submit("/side Question");
    h.pump_until_screen_shows("Side answer.");
    h.pump_until_turn_ends();
    let side = h.app.bridge.session_id();
    h.settle_sidebar();
    h.send(AppEvent::Paste("side draft".into()));
    h.pump_until_screen_shows("side draft");
    h.click_on("›");
    assert_eq!(h.app.bridge.session_id(), Some(main));
    let layout = h.app.workspace.last_layout().unwrap();
    assert!(layout.closing.is_some());
    assert!(h.screen().contains("side draft"));
    h.click_on("‹");
    h.pump_until("the same side draft", |h| {
        h.app.bridge.session_id() == side && h.app.chat_widget.composer_text() == "side draft"
    });
    assert_eq!(h.server.requests().len(), 2);
}

#[test]
fn main_agent_entry_restores_the_parent_from_an_interactive_subagent() {
    let mut h = Harness::owned(vec![
        super::subagents::spawn_and_wait("Count the files."),
        assistant_events("Twelve files."),
        assistant_events("There are twelve."),
    ]);
    let parent = h.answered("Delegate the count.", "There are twelve.");
    let child = h.subagents_of(parent)[0];
    h.key_with(KeyCode::Right, KeyModifiers::ALT);
    h.pump_until("interactive child selected", |h| {
        h.app.bridge.session_id() == Some(child)
    });
    h.type_and_submit("/sidebar");
    click_text(&mut h, "Return to main conversation");
    h.pump_until("parent conversation focused", |h| {
        !h.app.workspace.sidebar.showing_panel() && h.app.bridge.session_id() == Some(parent)
    });
}

#[test]
fn chooser_can_scroll_past_selection_and_open_the_row_under_the_pointer() {
    let mut harness = Harness::owned(vec![assistant_events("Ready.")]);
    for index in 0..64 {
        std::fs::write(
            harness
                .home
                .path()
                .join(format!("project/item-{index:02}.txt")),
            format!("chosen file {index}"),
        )
        .unwrap();
    }
    harness.answered("Start", "Ready.");
    harness.type_and_submit("/sidebar");
    click_text(&mut harness, "Browse ");
    harness.pump_until_screen_shows("item-00.txt");
    for _ in 0..64 {
        pointer(&mut harness, 80, 16, MouseEventKind::ScrollDown);
        harness.app.draw(&mut harness.tui).unwrap();
    }
    click_text(&mut harness, "item-63.txt");
    harness.pump_until_screen_shows("chosen file 63");
}

#[test]
fn document_tabs_restore_the_reader_and_close_to_the_last_visited_file() {
    let mut harness = Harness::owned(vec![assistant_events("Ready.")]);
    for (name, text) in [
        ("first.txt", "First document"),
        ("second.txt", "Second document"),
    ] {
        std::fs::write(harness.home.path().join("project").join(name), text).unwrap();
    }
    harness.answered("Start", "Ready.");
    harness.type_and_submit("/sidebar");
    click_text(&mut harness, "Browse ");
    click_text(&mut harness, "first.txt");
    harness.pump_until_screen_shows("First document");
    harness.key(KeyCode::Esc);
    click_text(&mut harness, "second.txt");
    harness.pump_until_screen_shows("Second document");
    harness.key_with(KeyCode::Char('x'), KeyModifiers::CONTROL);
    harness.key(KeyCode::Up);
    harness.pump_until_screen_shows("First document");
    harness.key_with(KeyCode::Char('x'), KeyModifiers::CONTROL);
    harness.key(KeyCode::Char('w'));
    harness.pump_until_screen_shows("Second document");
}

#[test]
fn chooser_reflows_the_same_entries_and_their_click_targets_on_resize() {
    let mut h = Harness::owned(vec![assistant_events("Ready.")]);
    let docs = h.home.path().join("project/docs");
    std::fs::create_dir(&docs).unwrap();
    std::fs::write(docs.join("guide.md"), "Inside the guide").unwrap();
    h.answered("Start", "Ready.");
    h.tui.terminal.backend_mut().resize(120, 22);
    h.type_and_submit("/sidebar");
    click_text(&mut h, "Browse ");
    click_text(&mut h, "docs/");
    h.pump_until("both sidebar inventories", |h| {
        let screen = h.screen();
        screen.contains("guide.md") && !screen.contains("Loading conversations")
    });
    h.settle_sidebar();
    let narrow = h.screen();
    let sidebar = |frame: &str| {
        frame
            .lines()
            .filter_map(|line| line.rsplit_once('│').map(|(_, side)| side.trim_end()))
            .collect::<Vec<_>>()
            .join("\n")
    };
    insta::assert_snapshot!("chooser_at_40_columns", sidebar(&narrow));
    h.tui.terminal.backend_mut().resize(198, 22);
    h.app.draw(&mut h.tui).unwrap();
    insta::assert_snapshot!("chooser_at_66_columns", sidebar(&h.screen()));
    h.tui.terminal.backend_mut().resize(120, 22);
    h.app.draw(&mut h.tui).unwrap();
    let narrow = h.screen();
    let (row, line) = narrow
        .lines()
        .enumerate()
        .find(|(_, line)| line.contains("guide.md"))
        .unwrap();
    let col = line
        .find('│')
        .map(|n| line[..n].chars().count() as u16 + 6)
        .unwrap();
    for event in [
        MouseEventKind::Down(MouseButton::Left),
        MouseEventKind::Up(MouseButton::Left),
    ] {
        pointer(&mut h, col, row as u16 + 1, event);
    }
    h.pump_until_screen_shows("Inside the guide");
}

#[test]
fn chooser_shows_the_last_own_prompt_of_a_live_and_then_closed_saved_chat() {
    let mut harness = Harness::owned(vec![
        assistant_events("Ready."),
        assistant_events("First answer."),
        assistant_events("Second answer."),
    ]);
    let parent = harness.answered("Parent-only prompt", "Ready.");
    harness.app.bridge.set_page_size(1);
    harness.type_and_submit("/sidebar");
    click_text(&mut harness, "New side chat");
    harness.pump_until("a saved chat", |h| h.app.active_sidebar_chat().is_some());
    harness.key(KeyCode::Char('?'));
    harness.pump_until_screen_shows("Sidebar help");
    harness.key(KeyCode::Esc);
    harness.answered("Earlier prompt?", "First answer.");
    let saved = harness.answered("Latest    prompt", "Second answer.");

    // This empty saved fork still includes the parent's user message in model history.
    let agent = harness.runtime.slot().agent().unwrap();
    agent
        .create_side_conversation(parent, hanafubuki_agent::AgentSessionPersistence::Durable)
        .unwrap();
    harness.app.open_sidebar(&mut harness.tui);
    harness.pump_until("both saved chats listed", |h| {
        h.app.workspace.saved_chats.len() == 2
    });
    harness.pump_until_screen_shows("Latest prompt");
    harness.app.close_side_tab(&mut harness.tui, saved, false);
    harness.pump_until("the saved chat to leave memory", |h| {
        h.app.sidebar_chats().is_empty()
    });

    harness.app.open_sidebar(&mut harness.tui);
    let screen = harness.pump_until_screen_shows("Latest prompt");
    let divider = harness
        .app
        .workspace
        .last_layout()
        .unwrap()
        .divider
        .unwrap()
        .x;
    let chooser = screen
        .lines()
        .map(|line| {
            line.chars()
                .skip(usize::from(divider + 1))
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        chooser.lines().any(|line| line.trim() == "Latest prompt"),
        "{chooser}"
    );
    assert!(!chooser.contains("Parent-only prompt"), "{chooser}");
}

#[test]
fn a_narrow_sidebar_slides_to_full_width_and_preserves_its_closing_frame() {
    let mut h = Harness::owned(Vec::new());
    for width in [80, 99, 100] {
        h.tui.terminal.backend_mut().resize(width, 24);
        h.type_and_submit("/sidebar");
        h.settle_sidebar();
        let layout = h.app.workspace.last_layout().unwrap();
        let strip = layout.strip.unwrap();
        assert_eq!(strip.right(), width);
        if width < 100 {
            assert_eq!(strip.width, width);
            let halfway = h.app.workspace.pane_layout(layout.screen, None, 0.5);
            assert_eq!(halfway.strip.unwrap().x, width / 2);
            assert!(halfway.divider.is_none());
        } else {
            assert!(layout.divider.is_some());
        }
        h.key(KeyCode::Esc);
        assert!(h.app.workspace.closing_pane.is_some());
        h.pump_until("the last closing frame", |h| {
            h.app.workspace.closing_pane.is_none()
        });
    }
}

#[test]
fn chooser_drag_does_not_change_the_keyboard_target_and_the_footer_can_use_two_rows() {
    let mut h = Harness::owned(vec![assistant_events("Ready.")]);
    h.answered("Start", "Ready.");
    h.tui.terminal.backend_mut().resize(120, 24);
    h.type_and_submit("/sidebar");
    h.settle_sidebar();
    let (first, col) = h.find("New side chat");
    let (second, _) = h.find("Main agent");
    let right = h
        .app
        .workspace
        .last_layout()
        .unwrap()
        .strip
        .unwrap()
        .right()
        - 3;
    let before = h.tui.terminal.previous_buffer()[(col, first)].style();
    pointer(&mut h, right, second + 1, MouseEventKind::Moved);
    let frame = h.tui.terminal.previous_buffer();
    assert_eq!(frame[(col, first)].style(), before);
    let emphasis = frame[(right, second + 1)].style();
    assert_eq!(emphasis.bg, frame[(col, second)].style().bg);
    assert!(
        emphasis.bg != Some(ratatui::style::Color::Reset)
            || emphasis
                .add_modifier
                .contains(ratatui::style::Modifier::UNDERLINED)
    );
    pointer(
        &mut h,
        right,
        second + 1,
        MouseEventKind::Down(MouseButton::Left),
    );
    assert!(h.screen().contains("› + New side chat"), "{}", h.screen());
    assert!(h.tui.terminal.previous_buffer()[(col, second)]
        .modifier
        .contains(ratatui::style::Modifier::UNDERLINED | ratatui::style::Modifier::BOLD));
    pointer(&mut h, col, second, MouseEventKind::Drag(MouseButton::Left));
    pointer(&mut h, col, first, MouseEventKind::Up(MouseButton::Left));
    assert!(h.screen().contains("› + New side chat"), "{}", h.screen());
    assert!(h.screen().contains("ctrl-x x hide pane"), "{}", h.screen());
    assert!(h.find("Esc back").0 < h.find("ctrl-x x hide pane").0);
    click_text(&mut h, "ctrl-x x hide pane");
    h.pump_until("the chooser's second footer row hid the pane", |h| {
        h.app.workspace.sidebar.hidden
    });
}

#[test]
fn a_slow_side_read_keeps_the_list_and_only_its_own_reply_can_mark_the_row_failed() {
    use crate::app::WorkspaceEvent;
    use hanafubuki_agent_session_types::AgentSessionId;
    let mut h = Harness::owned(vec![assistant_events("Ready.")]);
    let parent = h.answered("Start", "Ready.");
    h.tui.terminal.backend_mut().resize(150, 26);
    h.type_and_submit("/sidebar");
    h.settle_sidebar();
    let a = AgentSessionId::new(771);
    let b = AgentSessionId::new(880);
    h.send(AppEvent::Workspace(WorkspaceEvent::SidebarSessions {
        parent,
        saved: Ok(vec![(a, "First".into()), (b, "Second".into())]),
        agents: Ok(vec![]),
    }));
    let read_error = |id| {
        AppEvent::Workspace(WorkspaceEvent::SidebarSession {
            parent,
            id,
            read: Err("Loading a conversation failed".into()),
        })
    };
    let (row, column) = h.find("First");
    for kind in [
        MouseEventKind::Down(MouseButton::Left),
        MouseEventKind::Up(MouseButton::Left),
    ] {
        pointer(&mut h, column, row, kind);
    }
    assert!(h.screen().contains("Opening… First"), "{}", h.screen());
    assert!(h.screen().contains("Second"));
    h.app.select_side_chat(&mut h.tui, b);
    h.send(read_error(a));
    assert!(h.screen().contains("Opening… Second"));
    assert!(!h.screen().contains("failed"));
    h.send(read_error(b));
    assert!(
        h.screen().contains("Open failed · Second"),
        "{}",
        h.screen()
    );
    assert!(h.screen().contains("Loading a conversation failed"));
    assert!(h.screen().contains("Open in sidebar"));
    assert_eq!(h.app.bridge.session_id(), Some(parent));
}

#[test]
fn all_close_cells_and_middle_click_ask_before_leaving_a_draft_in_the_chooser() {
    let mut h = Harness::owned(vec![
        assistant_events("Ready."),
        assistant_events("Side answer."),
    ]);
    let parent = h.answered("Start", "Ready.");
    h.type_and_submit("/side Question");
    h.pump_until_screen_shows("Side answer.");
    h.pump_until_turn_ends();
    let side = h.app.bridge.session_id();
    h.settle_sidebar();
    h.send(AppEvent::Paste("unsent draft".into()));
    h.key_with(KeyCode::Char('x'), KeyModifiers::CONTROL);
    h.key(KeyCode::Char('s'));
    h.pump_until_screen_shows("Open in sidebar");
    h.settle_sidebar();
    let (row, x) = h.find("×");
    for (col, button) in [
        (x - 1, MouseButton::Left),
        (x, MouseButton::Left),
        (x + 1, MouseButton::Left),
        (x - 3, MouseButton::Middle),
    ] {
        pointer(&mut h, col, row, MouseEventKind::Down(button));
        assert!(!h.app.workspace.sidebar.confirming());
        pointer(&mut h, col, row, MouseEventKind::Up(button));
        assert!(h.app.workspace.sidebar.confirming(), "{}", h.screen());
        assert_eq!(h.app.bridge.session_id(), Some(parent));
        h.key(KeyCode::Enter);
        assert!(!h.app.workspace.sidebar.confirming());
        h.pump_until_screen_shows("Open in sidebar");
    }
    pointer(&mut h, x - 4, row, MouseEventKind::Down(MouseButton::Left));
    pointer(&mut h, x, row, MouseEventKind::Up(MouseButton::Left));
    assert!(!h.app.workspace.sidebar.confirming());
    assert!(h.screen().contains("Open in sidebar"));
    h.key(KeyCode::Esc);
    h.pump_until("side draft after cancelling close", |h| {
        h.app.bridge.session_id() == side && h.app.chat_widget.composer_text() == "unsent draft"
    });
}

#[test]
fn file_footer_clicks_drive_the_visible_search_link_and_return_layers() {
    let mut h = Harness::owned(vec![assistant_events("Ready.")]);
    let project = h.home.path().join("project");
    std::fs::write(
        project.join("readme.md"),
        "Read [the sibling](sibling.rs) now",
    )
    .unwrap();
    std::fs::write(project.join("sibling.rs"), "let sibling = true;").unwrap();
    h.answered("Start", "Ready.");
    h.tui.terminal.backend_mut().resize(120, 20);
    h.type_and_submit("/sidebar");
    click_text(&mut h, "Browse ");
    click_text(&mut h, "readme.md");
    h.pump_until_screen_shows("the sibling");
    click_text(&mut h, "f3 find");
    h.pump_until_screen_shows("Find:");
    click_text(&mut h, "cancel");
    h.pump_until_screen_shows("Tab link");
    click_text(&mut h, "Tab link");
    h.pump_until_screen_shows("Esc clear link");
    click_text(&mut h, "Enter open");
    h.pump_until_screen_shows("let sibling = true;");
    click_text(&mut h, "Esc back");
    h.pump_until_screen_shows("Open in sidebar");
}

#[test]
fn transcript_link_drags_stay_in_the_transcript_and_a_modal_releases_the_divider() {
    let mut h = Harness::owned(vec![assistant_events(
        "[Local source](./missing.txt) plus text",
    )]);
    h.answered("Read", "Local source");
    h.tui.terminal.backend_mut().resize(140, 24);
    h.type_and_submit("/sidebar");
    h.settle_sidebar();
    let (row, x) = h.find("Local source");
    let (dest_y, dest_x) = h.find("New side chat");
    let divider = h.app.workspace.last_layout().unwrap().divider.unwrap();
    pointer(&mut h, x, row, MouseEventKind::Down(MouseButton::Left));
    assert!(h.app.transcript_view.captures_pointer());
    pointer(
        &mut h,
        dest_x,
        dest_y,
        MouseEventKind::Drag(MouseButton::Left),
    );
    pointer(
        &mut h,
        dest_x,
        dest_y,
        MouseEventKind::Up(MouseButton::Left),
    );
    assert!(!h.app.transcript_view.captures_pointer());
    assert!(h.screen().contains("Open in sidebar"));
    assert_eq!(
        h.app.workspace.last_layout().unwrap().divider,
        Some(divider)
    );
    pointer(
        &mut h,
        divider.x,
        divider.y,
        MouseEventKind::Down(MouseButton::Left),
    );
    assert!(h.app.workspace.is_dragging());
    h.app.open_resume_picker(&mut h.tui, false);
    assert!(h.app.resume_picker.is_some());
    assert!(!h.app.workspace.is_dragging());
    pointer(&mut h, x, row, MouseEventKind::Up(MouseButton::Left));
    assert_eq!(
        h.app.workspace.side_divider.region().map(|r| r.x),
        Some(divider.x)
    );
}
