use super::*;
use crate::render::renderable::Renderable;
use hanafubuki_agent_app_server_protocol::maintenance::{
    CheckStatus, DiagnosticCheck, UpdateDetails, UpdateNotice,
};
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::KeyModifiers;
use ratatui::style::{Color, Modifier};
use std::sync::mpsc::{channel, Receiver};

fn page(local: bool) -> (View, Receiver<AppEvent>) {
    let (sender, receiver) = channel();
    let mut view = View::new(AppEventSender::new(sender));
    view.snapshot.server = Some(ServerVersion {
        version: TUI_VERSION.into(),
        local,
        restart_pid: local.then_some(123),
        allow_force: local,
    });
    (view, receiver)
}

fn paint(view: &View, width: u16, height: u16) -> String {
    let mut buf = Buffer::empty(Rect::new(2, 3, width, height));
    view.render(buf.area, &mut buf);
    let mut text = String::new();
    for row in buf.area.rows() {
        for x in row.left()..row.right() {
            let cell = &buf[(x, row.y)];
            assert_eq!(cell.bg, Color::Reset);
            assert!(!cell.modifier.contains(Modifier::REVERSED));
            text.push_str(cell.symbol());
        }
        text.truncate(text.trim_end_matches(' ').len());
        text.push('\n');
    }
    text
}

fn click(view: &mut View, kind: MouseEventKind, column: u16, row: u16) {
    let mut mouse = MouseEvent {
        kind,
        column,
        row,
        modifiers: KeyModifiers::NONE,
    };
    if let MouseEventKind::Down(button) = kind {
        assert_eq!(view.pointer_key(mouse), None);
        mouse.kind = MouseEventKind::Up(button);
    }
    let key = view.pointer_key(mouse).unwrap();
    view.handle_key_event(key.into());
}

#[test]
fn a_resize_reflows_the_menu_and_uses_the_new_hit_areas_for_confirmation() {
    let (mut view, events) = page(true);
    let wide = paint(&view, 110, 19);
    assert!(wide.contains("Local daemon"));
    assert!(wide
        .lines()
        .any(|line| line.contains("Run diagnostics") && line.contains("providers")));
    let compact = paint(&view, 34, 8);
    assert!(compact.contains("› Check for updates"));
    assert!(compact.contains("Compare the installed"));
    assert!(!compact.contains("providers"));
    let install = compact
        .lines()
        .position(|l| l.contains("Install latest"))
        .unwrap();
    let left = MouseEventKind::Down(ratatui::crossterm::event::MouseButton::Left);
    click(&mut view, left, 4, 3 + install as u16);
    assert!(paint(&view, 34, 6).contains("› Cancel"));
    view.handle_key_event(KeyCode::Enter.into());
    assert!(events.try_recv().is_err());
    view.handle_key_event(KeyCode::Enter.into());
    let compact = paint(&view, 30, 5);
    let yes = compact
        .lines()
        .position(|l| l.contains("Install update"))
        .unwrap();
    click(&mut view, left, 4, 3 + yes as u16);
    assert!(matches!(
        events.try_recv().unwrap(),
        AppEvent::Maintenance(Event::Run(Action::Update))
    ));
}

#[test]
fn an_install_press_cannot_cross_rows_leave_the_page_or_outlive_confirmation() {
    use ratatui::crossterm::event::MouseButton::Left;
    let (mut view, events) = page(true);
    view.follow(Next::Install);
    paint(&view, 36, 8);
    let row = |index| {
        view.geometry
            .borrow()
            .hits
            .iter()
            .find(|(_, i)| *i == index)
            .unwrap()
            .0
    };
    let yes = row(1);
    let no = row(0);
    let mouse = |kind, area: Rect| MouseEvent {
        kind,
        column: area.x,
        row: area.y,
        modifiers: KeyModifiers::NONE,
    };
    let down = mouse(MouseEventKind::Down(Left), yes);
    let up = mouse(MouseEventKind::Up(Left), yes);
    for destination in [no, Rect::default()] {
        assert_eq!(view.pointer_key(down), None);
        assert_eq!(
            view.pointer_key(mouse(MouseEventKind::Up(Left), destination)),
            None
        );
        assert!(view.confirm.is_some());
    }
    assert_eq!(view.pointer_key(down), None);
    assert_eq!(
        view.pointer_key(mouse(MouseEventKind::Drag(Left), no)),
        None
    );
    assert_eq!(view.pointer_key(up), None);
    assert_eq!(view.pointer_key(down), None);
    view.handle_key_event(KeyCode::Esc.into());
    assert!(view.confirm.is_none());
    view.follow(Next::Install);
    paint(&view, 36, 8);
    assert_eq!(view.pointer_key(up), None);
    assert!(events.try_recv().is_err());
}

#[test]
fn diagnostics_scroll_as_wrapped_rows_and_copy_the_complete_server_report() {
    let (mut view, events) = page(false);
    let report = MaintenanceReport {
        output: "raw report\nunabridged".into(),
        code: 1,
        checks: vec![
            DiagnosticCheck {
                name: "data".into(),
                status: CheckStatus::Passed,
                detail: "/project/目录/with-a-very-long-name/and-space/data".into(),
            },
            DiagnosticCheck {
                name: "auth".into(),
                status: CheckStatus::Failed,
                detail: "No credential store".into(),
            },
            DiagnosticCheck {
                name: "online".into(),
                status: CheckStatus::Skipped,
                detail: "Use doctor --online".into(),
            },
        ],
        ..Default::default()
    };
    view.snapshot.status = Status::Finished(Action::Doctor, Ok(Arc::new(report)));
    let top = paint(&view, 34, 7);
    assert!(top.contains("1 passed · 1 failed · 1 skipped"), "{top}");
    assert!(top.contains("✓ data"));
    assert!(!top.contains("--online"));
    click(&mut view, MouseEventKind::ScrollDown, 6, 6);
    let scrolled = paint(&view, 34, 7);
    assert_ne!(top, scrolled);
    view.handle_key_event(KeyCode::End.into());
    assert!(paint(&view, 34, 7).contains("--online"));
    view.handle_key_event(KeyCode::Char('y').into());
    assert!(
        matches!(events.try_recv().unwrap(), AppEvent::Command(AppCommand::Copy(s)) if s == "raw report\nunabridged")
    );
    let large = paint(&view, 98, 20);
    assert!(large.contains("✓ data") && large.contains("× auth") && large.contains("– online"));
}

fn update() -> MaintenanceReport {
    MaintenanceReport {
        update: Some(UpdateDetails {
            latest_version: "99.0.0".into(),
            installed_version: Some("99.0.0".into()),
            executable: "/bin/hanafubuki-agent".into(),
            installation: "a released binary".into(),
            release_notes: "https://example.org/notes".into(),
            manual: None,
        }),
        ..Default::default()
    }
}

#[test]
fn the_running_server_and_independently_checked_local_cli_determine_the_next_step() {
    let (mut view, events) = page(false);
    view.snapshot.status = Status::Finished(Action::Update, Ok(Arc::new(update())));
    view.snapshot.installed_cli = Some("99.0.0".into());
    let remote = paint(&view, 80, 14);
    assert!(remote.contains("Remote server") && remote.contains("server host"));
    assert!(!remote.contains("› Restart"));
    view.handle_key_event(KeyCode::Enter.into());
    assert!(view.confirm.is_none() && events.try_recv().is_err());

    view.snapshot.server = page(true).0.snapshot.server;
    let compact = paint(&view, 24, 8);
    assert!(
        compact.contains("Update installed ·\nrestart pending\n› Restart TUI"),
        "{compact}"
    );
    view.handle_key_event(KeyCode::Enter.into());
    let confirm = paint(&view, 32, 5);
    assert!(confirm.contains("drafts") && confirm.contains("› Cancel"));
    view.handle_key_event(KeyCode::Esc.into());
    assert!(view.confirm.is_none() && events.try_recv().is_err());
    view.handle_key_event(KeyCode::Enter.into());
    view.handle_key_event(KeyCode::Down.into());
    view.handle_key_event(KeyCode::Enter.into());
    assert!(matches!(
        events.try_recv().unwrap(),
        AppEvent::Maintenance(Event::RestartTui)
    ));

    view.snapshot.installed_cli = Some(TUI_VERSION.into());
    assert!(!paint(&view, 80, 14).contains("› Restart"));
    view.snapshot.server.as_mut().unwrap().version = "0.0.1".into();
    assert!(paint(&view, 80, 14).contains("› Restart local daemon"));
    view.handle_key_event(KeyCode::Enter.into());
    assert!(paint(&view, 80, 14).contains("› Keep running"));
    view.handle_key_event(KeyCode::Down.into());
    view.handle_key_event(KeyCode::Enter.into());
    assert!(matches!(
        events.try_recv().unwrap(),
        AppEvent::Maintenance(Event::RestartDaemon(DaemonRestart::Graceful))
    ));
}

#[test]
fn manual_and_legacy_reports_stay_readable_without_offering_an_unsupported_install() {
    let (mut view, _) = page(true);
    let mut report = update();
    let details = report.update.as_mut().unwrap();
    details.installed_version = Some(TUI_VERSION.into());
    details.manual = Some("Rebuild this checkout.".into());
    report.notice = Some(UpdateNotice {
        version: "99.0.0".into(),
        action: "build".into(),
    });
    view.snapshot.status = Status::Finished(Action::CheckUpdates, Ok(Arc::new(report)));
    assert!(paint(&view, 80, 14).contains("Rebuild this checkout."));
    assert!(view.snapshot.follow_up().is_none());
    let legacy = serde_json::from_str(r#"{"code":0,"output":"old server\nsecond line"}"#).unwrap();
    view.snapshot.status = Status::Finished(Action::CheckUpdates, Ok(Arc::new(legacy)));
    assert!(paint(&view, 30, 8).contains("old server\nsecond line"));
}

#[test]
fn an_install_has_a_timer_and_retry_requires_another_confirmation() {
    let (mut view, events) = page(true);
    view.snapshot.status = Status::Running(Action::Update, Instant::now());
    assert!(view.next_deadline().is_some());
    view.handle_key_event(KeyCode::Enter.into());
    assert!(events.try_recv().is_err());
    view.snapshot.status = Status::Finished(Action::Update, Err("digest mismatch".into()));
    assert!(view.next_deadline().is_none());
    assert!(paint(&view, 35, 8).contains("digest mismatch"));
    view.handle_key_event(KeyCode::Char('r').into());
    assert!(paint(&view, 35, 8).contains("› Cancel"));
    view.handle_key_event(KeyCode::Enter.into());
    assert!(events.try_recv().is_err());
}

#[test]
fn force_is_opt_in_and_cancelling_returns_to_the_safe_choice_in_settings() {
    let (mut view, events) = page(true);
    view.snapshot.server.as_mut().unwrap().version = "0.0.1".into();
    view.handle_key_event(KeyCode::End.into());
    view.handle_key_event(KeyCode::Enter.into());
    for key in [KeyCode::Esc, KeyCode::Enter] {
        view.handle_key_event(KeyCode::Up.into());
        view.handle_key_event(KeyCode::Enter.into());
        let warning = paint(&view, 45, 10);
        assert!(
            warning
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .contains("Unsaved work may be lost.")
                && warning.contains("› Cancel"),
            "{warning}"
        );
        view.handle_key_event(key.into());
        assert!(events.try_recv().is_err());
        assert!(paint(&view, 30, 4).contains("› Keep running"));
    }
    for key in [KeyCode::Up, KeyCode::Enter, KeyCode::Down, KeyCode::Enter] {
        view.handle_key_event(key.into());
    }
    assert!(matches!(
        events.try_recv().unwrap(),
        AppEvent::Maintenance(Event::RestartDaemon(DaemonRestart::Force))
    ));
    view.snapshot.server.as_mut().unwrap().allow_force = false;
    view.handle_key_event(KeyCode::Enter.into());
    assert!(!paint(&view, 80, 14).contains("Force restart"));
}

#[test]
fn even_a_single_available_row_tracks_the_selected_action() {
    let (mut view, _) = page(true);
    view.follow(Next::RestartTui);
    assert!(paint(&view, 25, 1).contains("› Cancel"));
    view.handle_key_event(KeyCode::Down.into());
    assert!(paint(&view, 25, 1).contains("› Lose drafts & restart"));
}
