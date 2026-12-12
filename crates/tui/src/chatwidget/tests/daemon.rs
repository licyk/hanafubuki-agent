use super::{chat, drain, key, screen, AppEvent, KeyCode};

#[test]
fn daemon_version_notice_preserves_work_until_restart_is_selected() {
    let cli = env!("CARGO_PKG_VERSION");
    for (keys, restart) in [
        (vec![KeyCode::Esc], false),
        (vec![KeyCode::Enter], false),
        (vec![KeyCode::Down, KeyCode::Enter], true),
    ] {
        let (mut chat, events) = chat();
        chat.show_server_version("0.0.1", true, Some(17), true);
        let prompt = screen(&chat, 100);
        assert!(prompt.contains(&format!("Local daemon 0.0.1 · CLI {cli}")));
        for code in keys {
            chat.handle_key_event(key(code));
        }
        assert_eq!(
            events.try_iter().any(|event| matches!(
                event,
                AppEvent::RestartLocalDaemon(17, crate::DaemonRestart::Graceful)
            )),
            restart
        );
    }
    for version in [cli, "999.0.0"] {
        let (mut chat, events) = chat();
        chat.show_server_version(version, true, Some(17), true);
        assert!(!screen(&chat, 100).contains("Restart daemon"));
        assert!(drain(&events).0.is_empty());
    }
    let (mut chat, events) = chat();
    chat.show_server_version("0.0.1", false, None, false);
    assert!(!screen(&chat, 100).contains("Restart daemon"));
    assert!(drain(&events)
        .0
        .iter()
        .any(|msg| msg.contains("Manage updates on the server host.")));
}

#[test]
fn forced_restart_requires_explicit_second_choice() {
    for (keys, accept) in [
        (vec![KeyCode::Esc], false),
        (vec![KeyCode::Enter], false),
        (vec![KeyCode::Down, KeyCode::Enter], true),
    ] {
        let (mut chat, events) = chat();
        chat.show_server_version("0.0.1", true, Some(17), true);
        for code in [KeyCode::Down, KeyCode::Down, KeyCode::Enter] {
            chat.handle_key_event(key(code));
        }
        let mut confirm = false;
        for event in events.try_iter() {
            assert!(!matches!(event, AppEvent::RestartLocalDaemon(..)));
            if let AppEvent::ConfirmForceRestart(pid) = event {
                confirm = true;
                chat.confirm_force_restart(pid);
            }
        }
        assert!(confirm && screen(&chat, 100).contains("all connected clients"));
        for code in keys {
            chat.handle_key_event(key(code));
        }
        assert_eq!(
            events.try_iter().any(|event| matches!(
                event,
                AppEvent::RestartLocalDaemon(17, crate::DaemonRestart::Force)
            )),
            accept
        );
    }
}
