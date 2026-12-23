//! Phase 3 checks: settings and interface notices carry revisions, coalesce
//! behind one queued notice, and are ignored when already handled. Settings
//! reloads stop reading interface state, and the settings center coalesces
//! refreshes while a catalog read is pending.

use std::time::{Duration, Instant};

use super::Harness;
use crate::app_event::{AppEvent, AppEventSender};
use crate::transcript_mode::TranscriptMode;

/// Two terminal clients over the same standalone Agent receive the same
/// settings revision: each handles it once, and a repeated revision is
/// ignored by both.
#[test]
fn phase3_n_clients_handle_the_same_settings_revision_once() {
    let mut first = Harness::start(Vec::new());
    let mut second = Harness::start(Vec::new());
    first.pump_until_screen_shows("fixture-model");
    second.pump_until_screen_shows("fixture-model");
    for harness in [&mut first, &mut second] {
        let before = harness.app.render_mode == crate::history_cell::HistoryRenderMode::Raw;
        // Another connection writes the preference this interface follows.
        harness.write_server_settings(hanafubuki_agent::SettingsWrite {
            changes: vec![hanafubuki_agent::SettingChange {
                key: "tui.rawOutput".into(),
                op: hanafubuki_agent::SettingWriteOp::Set(serde_json::json!(!before)),
            }],
        });
        harness.deliver(AppEvent::SettingsChanged { revision: 7 });
        assert_ne!(
            harness.app.render_mode == crate::history_cell::HistoryRenderMode::Raw,
            before
        );

        // The server changes again, but the notice repeats revision 7: this
        // client already handled it and does not read again.
        harness.write_server_settings(hanafubuki_agent::SettingsWrite {
            changes: vec![hanafubuki_agent::SettingChange {
                key: "tui.rawOutput".into(),
                op: hanafubuki_agent::SettingWriteOp::Set(serde_json::json!(before)),
            }],
        });
        harness.deliver(AppEvent::SettingsChanged { revision: 7 });
        assert_ne!(
            harness.app.render_mode == crate::history_cell::HistoryRenderMode::Raw,
            before,
            "the repeated revision was ignored"
        );

        // A newer revision reads the final state.
        harness.deliver(AppEvent::SettingsChanged { revision: 8 });
        assert_eq!(
            harness.app.render_mode == crate::history_cell::HistoryRenderMode::Raw,
            before
        );
    }
}

/// Consecutive notices queued behind one another collapse into a single
/// event carrying the newest revision.
#[test]
fn phase3_consecutive_notices_coalesce_to_the_newest_revision() {
    let (tx, rx) = std::sync::mpsc::channel();
    let sender = AppEventSender::new(tx);
    for revision in 1..=5 {
        sender.send(AppEvent::SettingsChanged { revision });
    }
    for revision in 2..=4 {
        sender.send(AppEvent::InterfaceChanged { revision });
    }
    let queued: Vec<_> = rx.try_iter().collect();
    assert_eq!(
        queued.len(),
        2,
        "one notice per kind despite {} sends",
        5 + 3
    );
    assert!(matches!(
        &queued[0],
        AppEvent::SettingsChanged { revision: 1 }
    ));
    assert!(matches!(
        &queued[1],
        AppEvent::InterfaceChanged { revision: 2 }
    ));
    assert_eq!(sender.take_settings_revision(), Some(5));
    assert_eq!(sender.take_interface_revision(), Some(4));
    assert_eq!(sender.take_settings_revision(), None);
}

/// A `settings.changed` reload reads preferences, provider registry and
/// warnings, and no longer reads interface state. A stale revision leaves
/// the interface state untouched and does not re-adopt preferences.
#[test]
fn phase3_settings_changed_does_not_read_or_replace_interface_state() {
    let mut harness = Harness::start(Vec::new());
    harness.pump_until_screen_shows("fixture-model");
    harness.pump_until("the initial interface state", |h| h.app.tui_state.ready);

    let pinned = hanafubuki_agent::AgentSessionId::new(55);
    let agent = harness.runtime.slot().agent().unwrap();
    let call = agent.clone();
    agent
        .runtime()
        .block_on(async move {
            call.patch_interface_state(hanafubuki_agent::AgentInterfacePatch {
                pinned: vec![(pinned, true)],
                ..Default::default()
            })
        })
        .unwrap()
        .unwrap();
    // Not installed into this interface yet: only `interface.changed` reads
    // it, and `settings.changed` must not.
    assert!(!harness.app.tui_state.agents.pinned.contains(&pinned));

    harness.deliver(AppEvent::SettingsChanged { revision: 1 });
    assert!(
        !harness.app.tui_state.agents.pinned.contains(&pinned),
        "settings.changed does not read interface state"
    );
    harness.deliver(AppEvent::InterfaceChanged { revision: 1 });
    assert!(harness.app.tui_state.agents.pinned.contains(&pinned));

    // A repeated interface revision does not read or install again.
    let agent = harness.runtime.slot().agent().unwrap();
    let call = agent.clone();
    agent
        .runtime()
        .block_on(async move {
            call.patch_interface_state(hanafubuki_agent::AgentInterfacePatch {
                pinned: vec![(pinned, false)],
                ..Default::default()
            })
        })
        .unwrap()
        .unwrap();
    harness.deliver(AppEvent::InterfaceChanged { revision: 1 });
    assert!(
        harness.app.tui_state.agents.pinned.contains(&pinned),
        "a repeated interface revision is ignored"
    );
    harness.deliver(AppEvent::InterfaceChanged { revision: 2 });
    assert!(!harness.app.tui_state.agents.pinned.contains(&pinned));
}

/// While the settings center is closed, another connection's settings
/// notice never builds a catalog; when it is open, several notices during a
/// read collapse into one final refresh.
#[test]
fn phase3_settings_notices_do_not_build_a_catalog_when_closed() {
    let mut harness = Harness::start_with(Vec::new(), true, TranscriptMode::Owned);
    harness.pump_until_screen_shows("fixture-model");
    assert!(harness.app.workspace.settings().is_none());
    for revision in 1..=4 {
        harness.deliver(AppEvent::SettingsChanged { revision });
    }
    assert!(
        harness.app.workspace.settings().is_none(),
        "a settings notice with the center closed leaves it closed"
    );

    harness.type_and_submit("/config");
    harness.pump_until_screen_shows("esc close");
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        harness.app.draw(&mut harness.tui).unwrap();
        if harness.app.workspace.settings().is_some() {
            break;
        }
        let wait = deadline.saturating_duration_since(Instant::now());
        assert!(!wait.is_zero(), "the settings center did not open");
        while let Ok(event) = harness
            .events
            .recv_timeout(wait.min(Duration::from_millis(100)))
        {
            assert!(harness.app.handle_event(&mut harness.tui, event));
        }
    }
    // Several notices in one run while the center is open are coalesced by
    // the queued revision, and the center merges any that reach it while a
    // read is in flight into one final read.
    for revision in 5..=9 {
        harness
            .app
            .handle_event(&mut harness.tui, AppEvent::SettingsChanged { revision });
    }
    harness.pump_until("the center to settle", |h| {
        h.app
            .workspace
            .settings()
            .is_some_and(|center| center.hosted_command().is_none())
    });
    assert!(harness.app.workspace.settings().is_some());
}
