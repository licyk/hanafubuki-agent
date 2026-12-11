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
        chat.show_server_version("0.0.1", true, Some(17));
        let prompt = screen(&chat, 100);
        assert!(prompt.contains(&format!("Local daemon 0.0.1 · CLI {cli}")));
        for code in keys {
            chat.handle_key_event(key(code));
        }
        assert_eq!(
            events
                .try_iter()
                .any(|event| matches!(event, AppEvent::RestartLocalDaemon(17))),
            restart
        );
    }
    for version in [cli, "999.0.0"] {
        let (mut chat, events) = chat();
        chat.show_server_version(version, true, Some(17));
        assert!(!screen(&chat, 100).contains("Restart daemon"));
        assert!(drain(&events).0.is_empty());
    }
    let (mut chat, events) = chat();
    chat.show_server_version("0.0.1", false, None);
    assert!(!screen(&chat, 100).contains("Restart daemon"));
    assert!(drain(&events)
        .0
        .iter()
        .any(|msg| msg.contains("Manage updates on the server host.")));
}
