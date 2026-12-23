//! Phase 2 checks: first-char rendering and paste-burst frames never skip
//! the whole App frame, including modal, settings, approval and search.

use std::time::{Duration, Instant};

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::Harness;
use crate::agent_bridge::TurnUpdate;
use crate::app::WorkspaceEvent;
use crate::app_event::AppEvent;
use crate::history_cell::HistoryRenderMode;
use crate::pager_overlay::{Overlay, TranscriptOverlay};
use crate::transcript_mode::TranscriptMode;

fn key(code: KeyCode) -> AppEvent {
    AppEvent::Key(KeyEvent::new(code, KeyModifiers::NONE), Instant::now())
}

fn approval_request() -> hanafubuki_agent::ApprovalRequest {
    serde_json::from_value(serde_json::json!({
        "requestId": 1,
        "operationId": "call-1",
        "action": {
            "kind": "command_execution",
            "risk": "medium",
            "origin": {"type": "model"},
            "summary": "Run echo ok",
            "digest": "00",
            "details": null
        },
        "requestedAtMs": 0,
        "expiresAtMs": 0,
        "offersAllowForSession": false
    }))
    .unwrap()
}

#[test]
fn phase2_first_char_is_visible_on_the_first_frame_without_a_second_key() {
    for mode in [TranscriptMode::Terminal, TranscriptMode::Owned] {
        let mut harness = Harness::start_with(Vec::new(), true, mode);
        harness.pump_until_screen_shows("fixture-model");
        assert!(harness
            .app
            .handle_event(&mut harness.tui, key(KeyCode::Char('q'))));
        assert!(harness.app.chat_widget.buffering_paste());
        harness.app.draw(&mut harness.tui).unwrap();
        let row = harness
            .screen()
            .lines()
            .find(|line| line.contains('›'))
            .unwrap_or_default()
            .to_string();
        assert!(
            row.contains('q'),
            "{mode:?}: first char preview drew without another key or timeout"
        );
        assert_eq!(harness.app.chat_widget.composer_text(), "");
    }
}

#[test]
fn phase2_pending_paste_burst_does_not_skip_an_approval_frame() {
    let mut harness = Harness::start(Vec::new());
    harness.pump_until_screen_shows("fixture-model");
    assert!(harness
        .app
        .handle_event(&mut harness.tui, key(KeyCode::Char('a'))));
    assert!(harness.app.chat_widget.buffering_paste());
    harness
        .app
        .chat_widget
        .handle_turn_update(TurnUpdate::ApprovalRequested(approval_request()));
    harness.app.draw(&mut harness.tui).unwrap();
    let screen = harness.screen();
    assert!(screen.contains("Yes, proceed"), "{screen}");
    assert!(harness.app.chat_widget.buffering_paste());
}

#[test]
fn phase2_pending_paste_burst_does_not_skip_the_settings_frame() {
    let mut harness = Harness::start(Vec::new());
    harness.pump_until_screen_shows("fixture-model");
    assert!(harness
        .app
        .handle_event(&mut harness.tui, key(KeyCode::Char('a'))));
    assert!(harness.app.chat_widget.buffering_paste());
    assert!(harness.app.handle_event(
        &mut harness.tui,
        AppEvent::Workspace(WorkspaceEvent::OpenSettings {
            target: None,
            record: None,
        })
    ));
    harness.app.draw(&mut harness.tui).unwrap();
    let screen = harness.screen();
    assert!(screen.contains("Settings"), "{screen}");
}

#[test]
fn phase2_pending_paste_burst_does_not_skip_the_transcript_overlay() {
    let mut harness = Harness::start(Vec::new());
    harness.pump_until_screen_shows("fixture-model");
    assert!(harness
        .app
        .handle_event(&mut harness.tui, key(KeyCode::Char('a'))));
    assert!(harness.app.chat_widget.buffering_paste());
    let overlay = Overlay::Transcript(TranscriptOverlay::new(
        harness.app.transcript_cells.clone(),
        HistoryRenderMode::Rich,
    ));
    harness.app.open_overlay(&mut harness.tui, overlay);
    harness.app.draw(&mut harness.tui).unwrap();
    let screen = harness.screen();
    assert!(screen.contains("T R A N S C R I P T"), "{screen}");
}

#[test]
fn phase2_pending_paste_burst_does_not_skip_the_find_bar() {
    let mut harness = Harness::start_with(Vec::new(), true, TranscriptMode::Owned);
    harness.pump_until_screen_shows("fixture-model");
    harness.key(KeyCode::F(3));
    assert!(harness.app.transcript_view.is_search_editing());
    harness.app.chat_widget.handle_key_event_at(
        KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE),
        Instant::now(),
    );
    assert!(harness.app.chat_widget.buffering_paste());
    harness.app.draw(&mut harness.tui).unwrap();
    let screen = harness.screen();
    assert!(screen.contains("Find:"), "{screen}");
}

#[test]
fn phase2_single_ascii_char_flushes_to_typed_after_timeout_and_redraws_once() {
    let mut harness = Harness::start(Vec::new());
    harness.pump_until_screen_shows("fixture-model");
    let at = Instant::now();
    assert!(harness.app.handle_event(
        &mut harness.tui,
        AppEvent::Key(KeyEvent::new(KeyCode::Char('h'), KeyModifiers::NONE), at)
    ));
    assert!(harness.app.chat_widget.buffering_paste());
    harness.app.draw(&mut harness.tui).unwrap();
    assert!(harness.screen().contains('h'));
    // The timeout flushes the held char as typed input and the same frame
    // shows it in the composer without a second key.
    assert!(harness
        .app
        .chat_widget
        .on_paste_burst_deadline(at + Duration::from_secs(1)));
    harness.app.draw(&mut harness.tui).unwrap();
    let screen = harness.screen();
    assert!(screen.contains("› h"), "{screen}");
    assert_eq!(harness.app.chat_widget.composer_text(), "h");
}
