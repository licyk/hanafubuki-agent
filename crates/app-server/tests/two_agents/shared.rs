//! Several connections on one session: both follow it and see its events,
//! both may write under shared control, and exclusive control makes the
//! other subscribers read-only until the controller leaves or hands
//! control back. Settings and interface changes reach every connection.

use hanafubuki_agent_app_server_protocol::payload::SessionControlMode;
use hanafubuki_agent_plugin_remote::RemoteEvent;

use super::*;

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

    let answer = drive(&first, session, "First exchange.").await;
    assert!(answer.contains("First answer."), "{answer}");
    wait_for(&mut second_events, "the first connection's turn", |event| {
        matches!(event, RemoteEvent::SessionEvent { session_id, event }
            if session_id == &session.to_string()
                && event["kind"]["type"] == "turn_completed")
    })
    .await;

    // The second writes the session it joined, and the first sees that turn too.
    let answer = drive(&second, session, "Second exchange.").await;
    assert!(answer.contains("Second answer."), "{answer}");
    wait_for(&mut first_events, "the second connection's turn", |event| {
        matches!(event, RemoteEvent::SessionEvent { session_id, event }
            if session_id == &session.to_string()
                && event["kind"]["type"] == "turn_completed")
    })
    .await;

    // And the first still writes: shared control is not a takeover.
    let answer = drive(&first, session, "Third exchange.").await;
    assert!(answer.contains("Third answer."), "{answer}");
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
    wait_for(
        &mut second_events,
        "the settings change",
        |event| matches!(event, RemoteEvent::SettingsChanged { revision } if *revision > 0),
    )
    .await;

    let patch = AgentInterfacePatch {
        pinned: vec![(AgentSessionId::new(session), true)],
        ..Default::default()
    };
    let _: serde_json::Value = first.request(METHOD_INTERFACE_PATCH, &patch).await.unwrap();
    wait_for(
        &mut second_events,
        "the interface change",
        |event| matches!(event, RemoteEvent::InterfaceChanged { revision } if *revision > 0),
    )
    .await;

    first.disconnect();
    second.disconnect();
    server.listening.stop();
    shutdown_service(server.service).await;
}

/// Three connections on one server: back-to-back settings and interface
/// writes carry strictly increasing revisions to every connection, and the
/// last notice of each kind is what leaves the final state on each client.
#[tokio::test(flavor = "multi_thread")]
async fn three_connections_see_monotone_revisions_and_the_final_state() {
    use hanafubuki_agent::{
        AgentInterfacePatch, AgentSessionId, SettingChange, SettingWriteOp, SettingsWrite,
    };
    use hanafubuki_agent_app_server_client::RemoteEvent;
    use hanafubuki_agent_app_server_protocol::method::{
        METHOD_INTERFACE_PATCH, METHOD_INTERFACE_STATE,
    };
    use std::time::Instant;

    let server = served("shared-revisions", &[]).await;
    let mut clients = Vec::new();
    for _ in 0..3 {
        let client = client(server.address);
        client.connect().await.unwrap();
        let events = client.subscribe().unwrap();
        clients.push((client, events));
    }

    // Three settings writes, one after another, each announced at its own
    // revision.
    for raw in [true, false, true] {
        let _: serde_json::Value = clients[0]
            .0
            .settings_write(
                serde_json::to_value(SettingsWrite {
                    changes: vec![SettingChange {
                        key: "tui.rawOutput".into(),
                        op: SettingWriteOp::Set(serde_json::json!(raw)),
                    }],
                })
                .unwrap(),
            )
            .await
            .unwrap();
    }
    for (_, events) in clients.iter_mut() {
        let mut revisions = Vec::new();
        while revisions.len() < 3 {
            wait_for(events, "a settings revision", |event| {
                if let RemoteEvent::SettingsChanged { revision } = event {
                    revisions.push(*revision);
                }
                matches!(event, RemoteEvent::SettingsChanged { .. })
            })
            .await;
        }
        assert!(
            revisions.windows(2).all(|pair| pair[0] < pair[1]),
            "settings revisions must rise: {revisions:?}"
        );
    }

    // Three interface patches, each raising the state's revision.
    let mut pinned = Vec::new();
    for id in 50..53u64 {
        pinned.push(AgentSessionId::new(id));
        let patch = AgentInterfacePatch {
            pinned: vec![(AgentSessionId::new(id), true)],
            ..Default::default()
        };
        let _: serde_json::Value = clients[0]
            .0
            .request(METHOD_INTERFACE_PATCH, &patch)
            .await
            .unwrap();
    }
    let state: serde_json::Value = clients[0]
        .0
        .request(METHOD_INTERFACE_STATE, &serde_json::json!({}))
        .await
        .unwrap();
    let final_revision = state["revision"].as_u64().unwrap();
    assert!(final_revision >= 3);
    let rpc_start = Instant::now();
    let _: serde_json::Value = clients[0]
        .0
        .request(METHOD_INTERFACE_STATE, &serde_json::json!({}))
        .await
        .unwrap();
    let interface_read_ms = rpc_start.elapsed().as_millis();
    eprintln!(
        "phase5 metrics: connections=3 interface_read_rpc_ms={interface_read_ms} final_interface_revision={final_revision}"
    );
    let ids: Vec<u64> = state["agents"]["pinned"]
        .as_array()
        .unwrap()
        .iter()
        .map(|id| id.as_u64().unwrap())
        .collect();
    for id in &pinned {
        assert!(ids.contains(&id.value()), "{state}");
    }

    for (client, events) in clients.iter_mut() {
        let mut revisions = Vec::new();
        while revisions.len() < 3 {
            wait_for(events, "an interface revision", |event| {
                if let RemoteEvent::InterfaceChanged { revision } = event {
                    revisions.push(*revision);
                }
                matches!(event, RemoteEvent::InterfaceChanged { .. })
            })
            .await;
        }
        assert!(
            revisions.windows(2).all(|pair| pair[0] < pair[1]),
            "interface revisions must rise: {revisions:?}"
        );
        assert_eq!(*revisions.last().unwrap(), final_revision);
        client.disconnect();
    }
    server.listening.stop();
    shutdown_service(server.service).await;
}
