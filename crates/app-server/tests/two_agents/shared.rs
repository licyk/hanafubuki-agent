//! Several connections on one session: both follow it and see its events,
//! both may write under shared control, and exclusive control makes the
//! other subscribers read-only until the controller leaves or hands
//! control back. Settings and interface changes reach every connection.

use hanafubuki_agent_app_server_protocol::payload::SessionControlMode;
use hanafubuki_agent_plugin_remote::RemoteEvent;
use std::time::Duration;

use super::*;

/// Waits for a notification matching `done`, within a bounded wait.
async fn wait_for(
    events: &mut tokio::sync::broadcast::Receiver<RemoteEvent>,
    what: &str,
    done: impl Fn(&RemoteEvent) -> bool,
) {
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let event = events.recv().await.unwrap();
            if done(&event) {
                break;
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting for {what}"));
}

/// Two connections on one session under shared control: the second joins
/// without displacing the first, both receive the session's events, and
/// either may write.
#[tokio::test(flavor = "multi_thread")]
async fn two_connections_follow_one_session_and_both_write_it() {
    let server = served(
        "shared-session",
        &["First answer.", "Second answer.", "Third answer."],
    )
    .await;
    let first = client(server.address);
    let second = client(server.address);
    first.connect().await.unwrap();
    second.connect().await.unwrap();
    let session = first.create_session(None, None).await.unwrap();
    let mut first_events = first.subscribe().unwrap();
    let mut second_events = second.subscribe().unwrap();

    // The second connection joins the session while the first still holds
    // it: the answer says shared, and the first is not told it lost it.
    let resumed = second.resume(session).await.unwrap();
    assert_eq!(resumed["control"]["mode"], "shared");
    assert_eq!(resumed["control"]["canWrite"], true);

    assert!(drive(&first, session, "First exchange.")
        .await
        .contains("First answer."));
    wait_for(&mut second_events, "the first connection's turn", |event| {
        matches!(event, RemoteEvent::SessionEvent { session_id, event }
            if session_id == &session.to_string()
                && event["kind"]["type"] == "turn_completed")
    })
    .await;

    // The second writes the session it joined, and the first sees that turn too.
    assert!(drive(&second, session, "Second exchange.")
        .await
        .contains("Second answer."));
    wait_for(&mut first_events, "the second connection's turn", |event| {
        matches!(event, RemoteEvent::SessionEvent { session_id, event }
            if session_id == &session.to_string()
                && event["kind"]["type"] == "turn_completed")
    })
    .await;

    // And the first still writes: shared control is not a takeover.
    assert!(drive(&first, session, "Third exchange.")
        .await
        .contains("Third answer."));
    assert!(!first.driven_session_ids().is_empty());
    assert!(second.driven_session_ids().contains(&session));

    first.disconnect();
    second.disconnect();
    server.listening.stop();
    shutdown_service(server.service).await;
}

/// Exclusive control: the controller writes, the other subscribers read and
/// are told; when the controller leaves, the session goes back to shared.
#[tokio::test(flavor = "multi_thread")]
async fn exclusive_control_makes_the_other_subscribers_read_only() {
    let server = served("exclusive-control", &["Held answer.", "After exclusive."]).await;
    let first = client(server.address);
    let second = client(server.address);
    first.connect().await.unwrap();
    second.connect().await.unwrap();
    let session = first.create_session(None, None).await.unwrap();
    second.resume(session).await.unwrap();
    let mut first_events = first.subscribe().unwrap();

    let state = second
        .set_session_control(session, SessionControlMode::Exclusive)
        .await
        .unwrap();
    assert!(state.can_write);
    assert_eq!(state.mode, SessionControlMode::Exclusive);
    wait_for(
        &mut first_events,
        "the first connection's control change",
        |event| {
            matches!(event, RemoteEvent::SessionControlChanged { session_id, can_write: false, .. }
            if session_id == &session.to_string())
        },
    )
    .await;

    assert!(first
        .prompt(session, "Blocked.")
        .await
        .expect_err("a read-only connection cannot prompt")
        .contains("read-only"));
    assert!(first
        .set_session_mode(session, "plan")
        .await
        .expect_err("a read-only connection cannot change the mode")
        .contains("read-only"));
    assert!(drive(&second, session, "Write while in control.")
        .await
        .contains("Held answer."));

    // The controller leaves: the session is shared again for whoever remains.
    second.disconnect();
    wait_for(
        &mut first_events,
        "the session's return to shared control",
        |event| {
            matches!(event, RemoteEvent::SessionControlChanged { session_id, can_write: true, .. }
            if session_id == &session.to_string())
        },
    )
    .await;
    assert!(drive(&first, session, "Write after the controller left.")
        .await
        .contains("After exclusive."));

    first.disconnect();
    server.listening.stop();
    shutdown_service(server.service).await;
}

/// Settings and interface state changes reach every connection of the
/// server, whichever session it follows, as a notice to read again.
#[tokio::test(flavor = "multi_thread")]
async fn settings_and_interface_changes_reach_every_connection() {
    use hanafubuki_agent::{
        AgentInterfacePatch, AgentSessionId, SettingChange, SettingWriteOp, SettingsWrite,
    };
    use hanafubuki_agent_app_server_protocol::method::METHOD_INTERFACE_PATCH;

    let server = served("shared-settings", &[]).await;
    let first = client(server.address);
    let second = client(server.address);
    first.connect().await.unwrap();
    second.connect().await.unwrap();
    let session = first.create_session(None, None).await.unwrap();
    second.resume(session).await.unwrap();
    let mut second_events = second.subscribe().unwrap();

    let ignored: serde_json::Value = first
        .settings_write(
            serde_json::to_value(SettingsWrite {
                changes: vec![SettingChange {
                    key: "tui.statusLineColors".into(),
                    op: SettingWriteOp::Set(serde_json::json!(false)),
                }],
            })
            .unwrap(),
        )
        .await
        .unwrap();
    let _ = ignored;
    wait_for(&mut second_events, "the settings change", |event| {
        matches!(event, RemoteEvent::SettingsChanged)
    })
    .await;

    let patch = AgentInterfacePatch {
        pinned: vec![(AgentSessionId::new(session), true)],
        ..Default::default()
    };
    let _: serde_json::Value = first.request(METHOD_INTERFACE_PATCH, &patch).await.unwrap();
    wait_for(&mut second_events, "the interface change", |event| {
        matches!(event, RemoteEvent::InterfaceChanged)
    })
    .await;

    first.disconnect();
    second.disconnect();
    server.listening.stop();
    shutdown_service(server.service).await;
}
