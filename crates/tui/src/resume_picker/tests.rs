// Modified from OpenAI Codex rust-v0.93.0 (Apache-2.0).

use super::*;
use chrono::Duration;
use insta::assert_snapshot;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::custom_terminal::Terminal;
use crate::test_support::VT100Backend;

fn rows(count: usize) -> Vec<Row> {
    let now = Utc::now();
    (0..count)
        .map(|idx| Row {
            session_id: AgentSessionId::new(idx as u64 + 1),
            preview: format!("item-{idx}"),
            updated_at: Some(now - Duration::days(idx as i64)),
            cwd: None,
            branch: None,
        })
        .collect()
}

fn picker_with(rows: Vec<Row>, view_rows: usize) -> ResumePicker {
    let mut picker = ResumePicker::new(true, None, None);
    picker.loaded = true;
    picker.rows = rows;
    picker.update_view_rows(view_rows);
    picker
}

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn down(column: u16, row: u16) -> ratatui::crossterm::event::MouseEvent {
    use ratatui::crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
    MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column,
        row,
        modifiers: KeyModifiers::NONE,
    }
}

fn click(picker: &mut ResumePicker, column: u16, row: u16) -> Option<KeyCode> {
    use ratatui::crossterm::event::{MouseButton, MouseEventKind};
    let mut event = down(column, row);
    assert_eq!(picker.pointer_event(event), None);
    event.kind = MouseEventKind::Up(MouseButton::Left);
    picker.pointer_event(event).map(|k| k.code)
}

/// The picker narrows to the working directory until the arrows widen it,
/// as Codex's does.
#[test]
fn the_arrows_move_the_filter_between_the_directory_and_every_workspace() {
    let mut picker = ResumePicker::new(true, None, Some("/work/app".to_string()));
    assert_eq!(picker.filter, SessionFilter::Cwd);
    let request = picker.page_request().expect("the first page is asked for");
    assert_eq!(request.cwd.as_deref(), Some("/work/app"));

    picker.handle_key(key(KeyCode::Right));
    assert_eq!(picker.filter, SessionFilter::All);
    let request = picker.page_request().expect("the list is read again");
    assert_eq!(request.cwd, None, "every workspace's sessions");

    picker.handle_key(key(KeyCode::Left));
    assert_eq!(picker.filter, SessionFilter::Cwd);
    assert_eq!(
        picker.page_request().expect("the list is read again").cwd,
        Some("/work/app".to_string())
    );
}

/// Without a working directory there is nothing to narrow to.
#[test]
fn a_picker_without_a_working_directory_lists_every_workspace() {
    let picker = ResumePicker::new(true, None, None);
    assert_eq!(picker.filter, SessionFilter::All);
    assert_eq!(picker.page_request().expect("the first page").cwd, None);
}

/// A tab is what the pointer picks a filter with, and the tab already shown
/// is not a request to change anything.
#[test]
fn clicking_a_tab_selects_its_filter() {
    let mut picker = ResumePicker::new(true, None, Some("/work/app".to_string()));
    picker.loaded = true;
    picker.rows = rows(3);
    picker.update_view_rows(3);
    assert_eq!(picker.filter, SessionFilter::Cwd);
    let area = Rect::new(0, 0, 80, 9);
    let mut buffer = Buffer::empty(area);
    picker.render(area, &mut buffer);

    let all = *picker
        .filter_tabs
        .iter()
        .find(|hit| hit.filter == SessionFilter::All)
        .expect("the every-workspace tab");
    assert_eq!(
        click(&mut picker, all.area.x + 1, all.area.y),
        Some(KeyCode::Right)
    );
    assert_eq!(
        click(&mut picker, all.area.x + 1, all.area.y),
        Some(KeyCode::Right),
        "the tab shown is still the directory's until the key is handled"
    );

    picker.handle_key(key(KeyCode::Right));
    picker.render(area, &mut buffer);
    assert_eq!(picker.filter, SessionFilter::All);
    let selected = *picker
        .filter_tabs
        .iter()
        .find(|hit| hit.filter == SessionFilter::All)
        .expect("the every-workspace tab");
    assert_eq!(
        click(&mut picker, selected.area.x + 1, selected.area.y),
        None,
        "the filter already shown"
    );
    let directory = *picker
        .filter_tabs
        .iter()
        .find(|hit| hit.filter == SessionFilter::Cwd)
        .expect("the directory tab");
    assert_eq!(
        click(&mut picker, directory.area.x + 1, directory.area.y),
        Some(KeyCode::Left)
    );
}

#[test]
fn switching_filters_moves_the_reverse_video_highlight() {
    use ratatui::style::{Color, Modifier};

    let mut picker = ResumePicker::new(true, None, Some("/work/app".into()));
    let area = Rect::new(0, 0, 80, 9);
    for active in [SessionFilter::Cwd, SessionFilter::All] {
        let mut buffer = Buffer::empty(area);
        picker.render(area, &mut buffer);
        assert_eq!(picker.filter_tabs.len(), 2);
        for tab in &picker.filter_tabs {
            let cell = &buffer[(tab.area.x + 1, tab.area.y)];
            if tab.filter == active {
                let selected = crate::style::section_tab_style(true);
                assert_eq!(cell.fg, selected.fg.unwrap_or(Color::Reset));
                assert_eq!(cell.bg, selected.bg.unwrap_or(Color::Reset));
                assert_eq!(cell.modifier, selected.add_modifier);
            } else {
                assert_eq!(cell.modifier, Modifier::DIM);
            }
        }
        picker.handle_key(key(KeyCode::Right));
    }
}

/// The tabs take the row under the title whichever width the picker has,
/// as Codex's toolbar does, so the title never shares its row with them.
#[test]
fn the_tabs_take_the_row_under_the_title() {
    for width in [20, 46, 80] {
        let mut picker = picker_with(rows(3), 3);
        let area = Rect::new(0, 0, width, 10);
        let mut buffer = Buffer::empty(area);
        picker.render(area, &mut buffer);
        assert_eq!(
            picker.filter_tabs.first().expect("a tab").area.y,
            1,
            "the row under the title at width {width}"
        );
    }
}

#[test]
fn resume_table_snapshot() {
    let now = Utc::now();
    let rows = vec![
        Row {
            session_id: AgentSessionId::new(1),
            preview: String::from("Fix resume picker timestamps"),
            updated_at: Some(now - Duration::seconds(42)),
            cwd: Some(String::from("/home/user/projects/hanafubuki-agent")),
            branch: Some(String::from("main")),
        },
        Row {
            session_id: AgentSessionId::new(2),
            preview: String::from("Investigate lazy pagination cap"),
            updated_at: Some(now - Duration::minutes(35)),
            cwd: Some(String::from("/srv/app")),
            branch: Some(String::from("fix/pagination-cap-for-long-lists")),
        },
        Row {
            session_id: AgentSessionId::new(3),
            preview: String::from("Explain the codebase"),
            updated_at: Some(now - Duration::hours(2)),
            cwd: None,
            branch: None,
        },
    ];
    let mut picker = picker_with(rows, 3);
    picker.selected = 1;
    picker.scroll_top = 0;

    let metrics = calculate_column_metrics(&picker.rows);

    let width: u16 = 110;
    let height: u16 = 6;
    let backend = VT100Backend::new(width, height);
    let mut terminal = Terminal::with_options(backend).expect("terminal");
    terminal.set_viewport_area(Rect::new(0, 0, width, height));

    {
        let mut frame = terminal.get_frame();
        let area = frame.area();
        let segments = Layout::vertical([Constraint::Length(1), Constraint::Min(1)]).split(area);
        render_column_headers(frame.buffer_mut(), segments[0], &metrics);
        picker.render_list(frame.buffer_mut(), segments[1], &metrics);
    }
    terminal.flush().expect("flush");

    let snapshot = terminal
        .backend()
        .to_string()
        .lines()
        .map(str::trim_end)
        .collect::<Vec<_>>()
        .join("\n");
    assert_snapshot!("resume_picker_table", snapshot);
}

#[test]
fn resume_picker_screen_snapshot() {
    let mut picker = ResumePicker::new(true, None, None);
    picker.loaded = true;

    let width: u16 = 80;
    let height: u16 = 9;
    let backend = VT100Backend::new(width, height);
    let mut terminal = Terminal::with_options(backend).expect("terminal");
    terminal.set_viewport_area(Rect::new(0, 0, width, height));

    {
        let mut frame = terminal.get_frame();
        let area = frame.area();
        picker.render(area, frame.buffer_mut());
    }
    terminal.flush().expect("flush");

    let snapshot = terminal
        .backend()
        .to_string()
        .lines()
        .map(str::trim_end)
        .collect::<Vec<_>>()
        .join("\n");
    assert_snapshot!("resume_picker_screen", snapshot);
}

/// The keys take the rows they need rather than being cut at the right
/// edge. A narrow picker shows every one of them.
#[test]
fn resume_picker_wraps_its_keys_on_a_narrow_screen() {
    let mut picker = picker_with(rows(3), 3);
    picker.loaded = true;

    let width: u16 = 46;
    let height: u16 = 10;
    let backend = VT100Backend::new(width, height);
    let mut terminal = Terminal::with_options(backend).expect("terminal");
    terminal.set_viewport_area(Rect::new(0, 0, width, height));

    {
        let mut frame = terminal.get_frame();
        let area = frame.area();
        picker.render(area, frame.buffer_mut());
    }
    terminal.flush().expect("flush");

    let snapshot = terminal
        .backend()
        .to_string()
        .lines()
        .map(str::trim_end)
        .collect::<Vec<_>>()
        .join("\n");
    assert_snapshot!("resume_picker_narrow_wraps_keys", snapshot);
}

#[test]
fn page_navigation_uses_view_rows() {
    let mut picker = picker_with(rows(20), 5);

    assert_eq!(picker.selected, 0);
    picker.handle_key(key(KeyCode::PageDown));
    assert_eq!(picker.selected, 5);

    picker.handle_key(key(KeyCode::PageDown));
    assert_eq!(picker.selected, 10);

    picker.handle_key(key(KeyCode::PageUp));
    assert_eq!(picker.selected, 5);
}

#[test]
fn up_at_bottom_does_not_scroll_when_visible() {
    let mut picker = picker_with(rows(10), 5);

    picker.selected = picker.rows.len().saturating_sub(1);
    picker.ensure_selected_visible();

    let initial_top = picker.scroll_top;
    assert_eq!(initial_top, picker.rows.len().saturating_sub(5));

    picker.handle_key(key(KeyCode::Up));

    assert_eq!(picker.scroll_top, initial_top);
    assert_eq!(picker.selected, picker.rows.len().saturating_sub(2));
}

#[test]
fn enter_resumes_the_selected_session_and_esc_starts_fresh() {
    let mut picker = picker_with(rows(3), 5);
    picker.handle_key(key(KeyCode::Down));
    assert_eq!(
        picker.handle_key(key(KeyCode::Enter)),
        Some(SessionSelection::Resume(AgentSessionId::new(2)))
    );
    assert_eq!(
        picker.handle_key(key(KeyCode::Esc)),
        Some(SessionSelection::StartFresh)
    );
    assert_eq!(
        picker.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL)),
        Some(SessionSelection::Exit)
    );
}

#[test]
fn more_is_asked_for_near_the_end_and_a_query_starts_over() {
    let mut picker = picker_with(rows(10), 5);
    picker.next_cursor = Some("next".to_string());
    assert_eq!(picker.page_request(), None);

    picker.selected = 5;
    let request = picker.page_request().expect("a page near the end");
    assert_eq!(request.cursor.as_deref(), Some("next"));
    assert_eq!(request.search, None);

    picker.handle_key(key(KeyCode::Char('f')));
    picker.handle_key(key(KeyCode::Char('x')));
    let request = picker.page_request().expect("the query's first page");
    assert_eq!(request.cursor, None);
    assert_eq!(request.search.as_deref(), Some("fx"));
    assert!(picker.rows.is_empty());
}

#[test]
fn tab_lists_the_archived_sessions_and_ctrl_a_archives_or_restores() {
    let mut picker = picker_with(rows(3), 5);
    let ctrl_a = KeyEvent::new(KeyCode::Char('a'), KeyModifiers::CONTROL);
    let request = picker.page_request().map(|request| request.lifecycle);
    assert_eq!(request, None);

    picker.handle_key(key(KeyCode::Down));
    assert_eq!(picker.handle_key(ctrl_a), None);
    let archived = AgentSessionId::new(2);
    assert_eq!(
        picker.take_archive_request(),
        Some(ArchiveRequest {
            session_id: archived,
            archive: true
        })
    );
    assert_eq!(picker.take_archive_request(), None);
    picker.archive_done(archived, Ok(()));
    let left: Vec<u64> = picker
        .rows
        .iter()
        .map(|row| row.session_id.value())
        .collect();
    assert_eq!(left, [1, 3]);
    assert_eq!(picker.notice.as_deref(), Some("Session archived"));

    picker.handle_key(key(KeyCode::Tab));
    assert!(picker.rows.is_empty());
    let request = picker
        .page_request()
        .expect("the archived sessions' first page");
    assert_eq!(request.lifecycle, AgentSessionLifecycle::Archived);
    picker.rows = rows(1);
    picker.loaded = true;
    // Enter on an archived session restores it.
    assert_eq!(picker.handle_key(key(KeyCode::Enter)), None);
    assert_eq!(
        picker.take_archive_request(),
        Some(ArchiveRequest {
            session_id: AgentSessionId::new(1),
            archive: false
        })
    );
    picker.archive_done(AgentSessionId::new(1), Err("stale".to_string()));
    assert_eq!(
        picker.notice.as_deref(),
        Some("The session was not restored: stale")
    );
}

#[test]
fn the_shown_session_is_not_archived_from_the_picker() {
    let mut picker = ResumePicker::new(false, Some(AgentSessionId::new(1)), None);
    picker.loaded = true;
    picker.rows = rows(2);
    picker.handle_key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::CONTROL));
    assert_eq!(picker.take_archive_request(), None);
    assert_eq!(
        picker.notice.as_deref(),
        Some("Use /archive to archive the current session")
    );
}

#[test]
fn a_query_given_at_opening_is_searched_from_the_start() {
    let picker = ResumePicker::new(false, None, None).with_query("login fix".to_string());
    let request = picker.page_request().expect("the query's first page");
    assert_eq!(request.search.as_deref(), Some("login fix"));
    assert_eq!(request.lifecycle, AgentSessionLifecycle::Available);
}

#[test]
fn a_long_directory_keeps_its_end() {
    let shortened = shorten_directory("/home/someone/projects/a-rather-long-repository-name");
    assert_eq!(UnicodeWidthStr::width(shortened.as_str()), DIRECTORY_WIDTH);
    assert!(shortened.starts_with('…'), "{shortened}");
    assert!(shortened.ends_with("long-repository-name"), "{shortened}");
    assert_eq!(shorten_directory("/srv/app"), "/srv/app");
}

#[test]
fn a_slow_page_cannot_cross_a_filter_change_or_a_new_picker() {
    let mut picker = ResumePicker::new(true, None, Some("/work".into()));
    let (first, _) = picker.next_request().unwrap();
    for code in [
        KeyCode::Right,
        KeyCode::Tab,
        KeyCode::Char('a'),
        KeyCode::Char('b'),
    ] {
        picker.handle_key(key(code));
        assert!(picker.next_request().is_none());
    }
    picker.receive(first, Reply::Page(Err("stale error".into())));
    let (current, Request::Page(query)) = picker.next_request().unwrap() else {
        panic!("the latest query is missing")
    };
    assert_eq!(query.search.as_deref(), Some("ab"));
    assert_eq!(query.lifecycle, AgentSessionLifecycle::Archived);
    assert_eq!(query.cwd, None);
    assert_eq!(query.cursor, None);
    let mut reopened = ResumePicker::new(true, None, Some("/work".into()));
    let (next, _) = reopened.next_request().unwrap();
    reopened.receive(current, Reply::Page(Err("closed".into())));
    assert!(reopened.error.is_none());
    assert!(reopened.next_request().is_none());
    reopened.receive(
        next,
        Reply::Page(Ok(AgentSessionPage {
            sessions: vec![],
            next_cursor: Some("more".to_string()),
        })),
    );
    assert!(
        matches!(reopened.next_request(), Some((_,Request::Page(q))) if q.cursor.as_deref()==Some("more"))
    );
}

#[test]
fn a_pending_archive_is_sent_once_and_refreshes_the_current_filter() {
    let mut picker = picker_with(rows(2), 5);
    let archive = KeyEvent::new(KeyCode::Char('a'), KeyModifiers::CONTROL);
    picker.handle_key(archive);
    let (id, Request::Archive(change)) = picker.next_request().unwrap() else {
        panic!()
    };
    picker.handle_key(archive);
    picker.handle_key(key(KeyCode::Tab));
    assert!(picker.next_request().is_none());
    picker.receive(id, Reply::Archived(change, Ok(())));
    assert!(
        matches!(picker.next_request(), Some((_,Request::Page(q))) if q.lifecycle == AgentSessionLifecycle::Archived)
    );
}

#[test]
fn row_release_requires_the_same_visible_session_and_a_click() {
    use ratatui::crossterm::event::{MouseButton::Left, MouseEventKind};
    let mut picker = picker_with(rows(8), 4);
    let area = Rect::new(4, 3, 55, 13);
    let mut buf = Buffer::empty(area);
    picker.render(area, &mut buf);
    let mut event = down(picker.list_area.x + 1, picker.list_area.y + 1);
    assert_eq!(picker.pointer_event(event), None);
    picker.rows.swap(1, 2);
    picker.render(area, &mut buf);
    event.kind = MouseEventKind::Up(Left);
    assert_eq!(picker.pointer_event(event), None);
    assert_eq!(picker.selected, 0);
    for kind in [
        MouseEventKind::Down(Left),
        MouseEventKind::Drag(Left),
        MouseEventKind::Up(Left),
    ] {
        event.kind = kind;
        assert_eq!(picker.pointer_event(event), None);
    }
    let code = click(&mut picker, event.column, event.row).unwrap();
    assert_eq!(
        picker.handle_key(key(code)),
        Some(SessionSelection::Resume(AgentSessionId::new(3)))
    );
}

#[test]
fn adaptive_columns_keep_the_session_and_the_back_action_in_a_short_view() {
    let mut picker = picker_with(rows(8), 4);
    picker.at_startup = false;
    picker.selected = 6;
    picker.rows[6].branch = Some("release/🌸-preview".into());
    picker.rows[6].cwd = Some("/a/very/long/workspace/name".into());
    for (width, height) in [
        (0, 0),
        (1, 1),
        (15, 3),
        (32, 12),
        (40, 9),
        (66, 12),
        (120, 18),
    ] {
        let area = Rect::new(0, 0, width, height);
        let mut buf = Buffer::empty(area);
        picker.render(area, &mut buf);
        let mut targets = Vec::new();
        picker.hover_targets(&mut targets);
        assert!(targets
            .iter()
            .all(|r| r.intersection(area) == *r && !r.is_empty()));
        if width < 15 {
            continue;
        }
        let text: String = buf.content.iter().map(|c| c.symbol()).collect();
        assert!(
            text.contains("item-6") && text.contains("esc back"),
            "{text}"
        );
        assert!(picker.list_area.height > 0);
        let at = text.find("esc back").unwrap();
        let cell = text[..at].chars().count() as u16;
        let key = click(&mut picker, cell % width, cell / width);
        assert_eq!(key, Some(KeyCode::Esc));
    }
}

#[test]
fn archive_and_quit_footer_keep_modifiers_and_archive_tracks_the_selected_session() {
    use ratatui::crossterm::event::{MouseButton::Left, MouseEventKind};
    let mut picker = picker_with(rows(8), 4);
    let area = Rect::new(4, 3, 100, 15);
    let mut buf = Buffer::empty(area);
    picker.render(area, &mut buf);
    let point = |buf: &Buffer, word: &str| {
        area.rows()
            .find_map(|r| {
                let text = r.positions().map(|p| buf[p].symbol()).collect::<String>();
                text.find(word)
                    .map(|x| down(r.x + text[..x].chars().count() as u16, r.y))
            })
            .unwrap()
    };
    let mut event = point(&buf, "ctrl + a");
    assert_eq!(picker.pointer_event(event), None);
    picker.rows.swap(0, 1);
    picker.render(area, &mut buf);
    event.kind = MouseEventKind::Up(Left);
    assert_eq!(picker.pointer_event(event), None);
    for (word, ch) in [("ctrl + a", 'a'), ("quit", 'c')] {
        let mut event = point(&buf, word);
        assert_eq!(picker.pointer_event(event), None);
        event.kind = MouseEventKind::Up(Left);
        assert_eq!(
            picker.pointer_event(event),
            Some(KeyEvent::new(KeyCode::Char(ch), KeyModifiers::CONTROL))
        );
    }
}
