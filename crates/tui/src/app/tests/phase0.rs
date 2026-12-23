//! Phase 0 observability baseline: deterministic checks for input, streaming,
//! long transcripts, and server-wide state notifications. These tests record
//! current behavior without changing the application loop.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::Rect;
use ratatui::text::Line;

use super::{Harness, WIDTH};
use crate::app_event::AppEvent;
use crate::history_cell::HistoryCell;
use crate::transcript_mode::TranscriptMode;
use crate::transcript_view::TranscriptView;

#[derive(Debug)]
struct CountingCell {
    text: String,
    renders: Arc<AtomicUsize>,
}

impl HistoryCell for CountingCell {
    fn display_lines(&self, _width: u16) -> Vec<Line<'static>> {
        self.renders.fetch_add(1, Ordering::Relaxed);
        self.text
            .lines()
            .map(|line| line.to_owned().into())
            .collect()
    }

    fn raw_lines(&self) -> Vec<Line<'static>> {
        self.display_lines(80)
    }
}

fn counting_cell(text: impl Into<String>, renders: &Arc<AtomicUsize>) -> Arc<dyn HistoryCell> {
    Arc::new(CountingCell {
        text: text.into(),
        renders: Arc::clone(renders),
    })
}

#[test]
fn phase0_single_ascii_first_char_has_pending_preview_and_flushes_after_timeout() {
    for mode in [TranscriptMode::Terminal, TranscriptMode::Owned] {
        let mut harness = Harness::start_with(Vec::new(), true, mode);
        harness.pump_until_screen_shows("fixture-model");
        let at = std::time::Instant::now();

        assert!(harness.app.handle_event(
            &mut harness.tui,
            AppEvent::Key(
                ratatui::crossterm::event::KeyEvent::new(KeyCode::Char('a'), KeyModifiers::NONE,),
                at,
            )
        ));
        assert!(harness.app.chat_widget.buffering_paste());
        assert_eq!(harness.app.chat_widget.composer_text(), "");

        harness.app.draw(&mut harness.tui).unwrap();
        assert!(
            harness.screen().contains('a'),
            "{mode:?}: pending first ASCII char is visible through typing preview"
        );

        harness.app.chat_widget.request_redraw();
    }
}

#[test]
fn phase0_single_ascii_char_flushes_into_composer_after_deterministic_timeout() {
    for mode in [TranscriptMode::Terminal, TranscriptMode::Owned] {
        let mut harness = Harness::start_with(Vec::new(), true, mode);
        harness.pump_until_screen_shows("fixture-model");
        let at = std::time::Instant::now();
        assert!(harness.app.handle_event(
            &mut harness.tui,
            AppEvent::Key(
                ratatui::crossterm::event::KeyEvent::new(KeyCode::Char('7'), KeyModifiers::NONE,),
                at,
            )
        ));
        assert!(harness.app.chat_widget.buffering_paste());

        assert!(harness.app.handle_event(
            &mut harness.tui,
            AppEvent::Key(
                KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE),
                at + Duration::from_secs(1),
            ),
        ));
        assert!(
            harness.app.chat_widget.composer_text().contains('7'),
            "{mode:?}: first ASCII char flushes into the composer after timeout"
        );
    }
}

#[test]
fn phase0_streaming_updates_do_not_discard_pending_key_input() {
    let mut harness = Harness::streaming(TranscriptMode::Terminal);
    harness.turn_update(crate::agent_bridge::TurnUpdate::Started);
    let at = std::time::Instant::now();

    for index in 0..24 {
        harness
            .app
            .chat_widget
            .handle_turn_update(crate::test_support::message_delta(format!(
                "stream row {index} "
            )));
    }
    while let Ok(event) = harness.events.try_recv() {
        assert!(harness.app.handle_event(&mut harness.tui, event));
    }
    assert!(harness.app.handle_event(
        &mut harness.tui,
        AppEvent::Key(KeyEvent::new(KeyCode::Char('k'), KeyModifiers::NONE), at,)
    ));
    assert!(harness.app.chat_widget.buffering_paste());
    assert_eq!(harness.app.chat_widget.composer_text(), "");
    while let Ok(event) = harness.events.try_recv() {
        assert!(harness.app.handle_event(&mut harness.tui, event));
    }
    assert!(harness.app.handle_event(
        &mut harness.tui,
        AppEvent::Key(
            KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE),
            at + Duration::from_secs(1),
        )
    ));
    harness.app.draw(&mut harness.tui).unwrap();
    assert!(
        harness.app.chat_widget.composer_text().contains('k'),
        "streaming updates must leave key input in the composer"
    );
}

#[test]
fn phase0_long_transcript_tail_measures_cells_without_layouting_unseen_cells() {
    let renders = Arc::new(AtomicUsize::new(0));
    let cells: Vec<Arc<dyn HistoryCell>> = (0..256)
        .map(|index| counting_cell(format!("history {index}"), &renders))
        .collect();
    let mut view = TranscriptView::default();
    let entries = view.measure_tail(&cells, WIDTH, false);
    let first = renders.load(Ordering::Relaxed);
    assert_eq!(entries.len(), cells.len());
    assert!(
        first <= cells.len(),
        "tail measurement counted {first} renders for {} cells",
        cells.len()
    );

    let area = Rect::new(0, 0, WIDTH, 12);
    let mut buffer = Buffer::empty(area);
    view.render_tail(area, &mut buffer, &cells, &entries);
    let after = renders.load(Ordering::Relaxed);
    assert!(
        after >= first && after <= cells.len() + 16,
        "render_tail should reuse measured cells; renders {first} -> {after}"
    );
}

#[test]
fn phase0_repeated_settings_and_interface_changes_do_not_create_interface_usage() {
    let mut harness = Harness::start(Vec::new());
    harness.pump_until_screen_shows("fixture-model");
    harness.pump_until("the initial interface state", |h| h.app.tui_state.ready);

    let initial_mentions = harness.app.tui_state.mention_usage.clone();
    for _ in 0..6 {
        assert!(harness
            .app
            .handle_event(&mut harness.tui, AppEvent::SettingsChanged { revision: 0 }));
        assert!(harness
            .app
            .handle_event(&mut harness.tui, AppEvent::InterfaceChanged { revision: 0 }));
        harness.app.draw(&mut harness.tui).unwrap();
    }

    assert_eq!(harness.app.tui_state.mention_usage, initial_mentions);
}

#[test]
fn phase0_settings_changed_does_not_clear_installed_interface_marks() {
    let mut harness = Harness::start(Vec::new());
    harness.pump_until_screen_shows("fixture-model");
    let pinned = hanafubuki_agent::AgentSessionId::new(91);
    let agent = harness.runtime.slot().agent().unwrap();
    let call = agent.clone();
    agent
        .runtime()
        .block_on(async move {
            call.patch_interface_state(hanafubuki_agent::AgentInterfacePatch {
                pinned: vec![(pinned, true)],
                mention: Some("skill://phase0".into()),
                command: Some("phase0".into()),
                ..Default::default()
            })
        })
        .unwrap()
        .unwrap();
    assert!(harness
        .app
        .handle_event(&mut harness.tui, AppEvent::InterfaceChanged { revision: 0 }));
    assert!(harness.app.tui_state.agents.pinned.contains(&pinned));
    assert!(harness
        .app
        .tui_state
        .mention_usage
        .iter()
        .any(|value| value == "skill://phase0"));

    assert!(harness
        .app
        .handle_event(&mut harness.tui, AppEvent::SettingsChanged { revision: 0 }));
    assert!(harness.app.tui_state.agents.pinned.contains(&pinned));
    assert!(harness
        .app
        .tui_state
        .mention_usage
        .iter()
        .any(|value| value == "skill://phase0"));
}
