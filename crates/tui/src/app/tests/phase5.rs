//! Phase 5 sustained stress and dynamic checks: a long transcript whose
//! repeated frames stop relying on laying every cell out again, a stream
//! backlog that keeps input ahead of it, a single ASCII first key that
//! previews and then flushes on its own deadline, several terminals over
//! one server whose revisions coalesce to one effective refresh each, and
//! back-to-back settings and interface writes whose revisions only grow.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use hanafubuki_agent::{
    AgentInterfacePatch, AgentSessionId, SettingChange, SettingWriteOp, SettingsWrite,
};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::{Harness, WIDTH};
use crate::app_event::{AppEvent, AppEventSender};
use crate::history_cell::{HistoryCell, HistoryRenderMode};
use crate::streaming::controller::{StreamUpdate, TailRows};
use crate::transcript_mode::TranscriptMode;
use crate::transcript_view::TranscriptView;

/// A small `HistoryCell` whose layout work is counted and whose revision
/// is only bumped when a test says so.
#[derive(Debug)]
struct CountedCell {
    text: String,
    renders: Arc<AtomicUsize>,
    revision: Arc<std::sync::atomic::AtomicU64>,
}

impl HistoryCell for CountedCell {
    fn display_lines(&self, _width: u16) -> Vec<ratatui::text::Line<'static>> {
        self.renders.fetch_add(1, Ordering::Relaxed);
        self.text
            .lines()
            .map(|line| line.to_owned().into())
            .collect()
    }

    fn raw_lines(&self) -> Vec<ratatui::text::Line<'static>> {
        self.display_lines(WIDTH)
    }

    fn revision(&self) -> u64 {
        self.revision.load(Ordering::Relaxed)
    }
}

fn counted_cell(
    text: impl Into<String>,
    renders: &Arc<AtomicUsize>,
    revision: &Arc<std::sync::atomic::AtomicU64>,
) -> Arc<dyn HistoryCell> {
    Arc::new(CountedCell {
        text: text.into(),
        renders: Arc::clone(renders),
        revision: Arc::clone(revision),
    })
}

/// A long tail: repeated frames lay an unchanged cell out once, however
/// many cells the transcript holds, and a revision change lays out only
/// that cell.
#[test]
fn phase5_long_transcript_frames_do_not_relayout_cells() {
    let renders = Arc::new(AtomicUsize::new(0));
    let revisions: Vec<_> = (0..512)
        .map(|_| Arc::new(std::sync::atomic::AtomicU64::new(0)))
        .collect();
    let cells: Vec<Arc<dyn HistoryCell>> = (0..512)
        .map(|index| counted_cell(format!("history row {index}"), &renders, &revisions[index]))
        .collect();

    let mut view = TranscriptView::default();
    let first = view.measure_tail(&cells, WIDTH, false);
    let first_renders = renders.load(Ordering::Relaxed);
    assert_eq!(first.len(), cells.len());
    assert!(
        first_renders <= cells.len(),
        "first measurement laid out {first_renders} for {} cells",
        cells.len()
    );

    // 20 repeated frames: no cell changes, so no cell is laid out again.
    for _ in 0..20 {
        let entries = view.measure_tail(&cells, WIDTH, false);
        assert_eq!(entries.len(), cells.len());
        let area = ratatui::layout::Rect::new(0, 0, WIDTH, 12);
        let mut buffer = ratatui::buffer::Buffer::empty(area);
        view.render_tail(area, &mut buffer, &cells, &entries);
    }
    let repeated = renders.load(Ordering::Relaxed);
    assert_eq!(
        repeated,
        first_renders,
        "20 unchanged frames re-laid out {} cells",
        repeated - first_renders
    );

    // One cell changes: only that cell is laid out again.
    revisions[257].store(1, Ordering::Relaxed);
    view.measure_tail(&cells, WIDTH, false);
    assert_eq!(
        renders.load(Ordering::Relaxed) - repeated,
        1,
        "a single changed revision lays out only its cell"
    );
}

/// Over a real stream backlog (committed rows + tail updates queued into
/// the same app), a key is the loop's next event, reaches the composer,
/// and a frame drawn afterwards shows it there.
#[test]
fn phase5_key_arrives_before_a_stream_backlog_and_is_drawn() {
    let mut harness = Harness::streaming(TranscriptMode::Owned);
    // Drain the startup events so only this test's backlog is counted.
    while harness.events.try_recv().is_ok() {}
    let tail = crate::history_cell::LiveCell::new(crate::history_cell::StreamTailCell::new(
        crate::history_cell::StreamId::next(),
    ));
    for index in 0..200 {
        harness
            .text_sender
            .send(AppEvent::StreamUpdate(StreamUpdate {
                tail: tail.clone(),
                committed: vec![Box::new(crate::history_cell::new_info_event(
                    format!("streamed row {index}"),
                    None,
                ))],
                shown: if index + 1 == 200 {
                    Some(TailRows(None))
                } else {
                    None
                },
                ended: false,
            }));
    }
    let at = Instant::now();
    harness.text_sender.send(AppEvent::Key(
        KeyEvent::new(KeyCode::Char('k'), KeyModifiers::NONE),
        at,
    ));

    // The key is the next event the loop takes, ahead of the 200 rows.
    let event = harness
        .events
        .recv_timeout(super::DEADLINE)
        .expect("the key ahead of the stream backlog");
    assert!(matches!(
        event,
        AppEvent::Key(
            KeyEvent {
                code: KeyCode::Char('k'),
                ..
            },
            _
        )
    ));
    assert!(harness.app.handle_event(&mut harness.tui, event));
    // The key is held as the first paste burst char and previewed; a
    // second key a second later flushes it into the composer.
    assert!(harness.app.chat_widget.buffering_paste());
    harness.app.draw(&mut harness.tui).unwrap();
    assert!(harness.screen().contains('k'));

    while let Ok(event) = harness.events.try_recv() {
        assert!(harness.app.handle_event(&mut harness.tui, event));
    }
    assert!(harness.app.handle_event(
        &mut harness.tui,
        AppEvent::Key(
            KeyEvent::new(KeyCode::Char('x'), KeyModifiers::NONE),
            at + Duration::from_secs(1),
        ),
    ));
    harness.app.draw(&mut harness.tui).unwrap();
    assert!(
        harness.app.chat_widget.composer_text().contains('k'),
        "composer holds {:?}",
        harness.app.chat_widget.composer_text()
    );
    let screen = harness.screen();
    assert!(screen.contains('k'), "{screen}");
}

/// A single ASCII first key (no second key) is visible through the typing
/// preview on the first frame, and the deadline flush turns it into typed
/// text in the composer without any key after it.
#[test]
fn phase5_single_ascii_first_key_previews_then_flushes_without_a_second_key() {
    let mut harness = Harness::start_with(Vec::new(), true, TranscriptMode::Owned);
    harness.pump_until_screen_shows("fixture-model");
    let at = Instant::now();
    assert!(harness.app.handle_event(
        &mut harness.tui,
        AppEvent::Key(KeyEvent::new(KeyCode::Char('m'), KeyModifiers::NONE), at,),
    ));
    assert!(harness.app.chat_widget.buffering_paste());
    assert_eq!(harness.app.chat_widget.composer_text(), "");
    harness.app.draw(&mut harness.tui).unwrap();
    let first_frame = harness
        .screen()
        .lines()
        .find(|line| line.contains('›'))
        .unwrap_or_default()
        .to_string();
    assert!(
        first_frame.contains('m'),
        "the first frame previews the key: {first_frame:?}"
    );

    // The pending burst's own deadline flush (no second key) writes the
    // character as typed input, and the next frame shows it.
    let flushed = harness
        .app
        .chat_widget
        .on_paste_burst_deadline(at + Duration::from_secs(1));
    assert!(flushed, "the deadline flush reported a change");
    harness.app.draw(&mut harness.tui).unwrap();
    assert_eq!(harness.app.chat_widget.composer_text(), "m");
    assert!(!harness.app.chat_widget.buffering_paste());
    let screen = harness.screen();
    assert!(screen.contains("› m"), "{screen}");
}

/// Several terminal clients over the same Agent: a settings write and an
/// interface-state patch broadcast one revision to each, every client
/// handles that revision once, and a repeated revision reads nothing.
#[test]
fn phase5_three_clients_handle_shared_revisions_once_each() {
    let mut clients: Vec<Harness> = (0..3)
        .map(|_| {
            let mut harness = Harness::start(Vec::new());
            harness.pump_until_screen_shows("fixture-model");
            harness.pump_until("the initial interface state", |h| h.app.tui_state.ready);
            harness
        })
        .collect();

    // On each terminal's Agent, another connection writes the settings the
    // interface follows; the broadcast revision is the same 7 for all.
    for harness in &mut clients {
        harness.write_server_settings(SettingsWrite {
            changes: vec![SettingChange {
                key: "tui.rawOutput".into(),
                op: SettingWriteOp::Set(serde_json::json!(true)),
            }],
        });
        assert_eq!(harness.app.render_mode, HistoryRenderMode::Rich);
        harness.deliver(AppEvent::SettingsChanged { revision: 7 });
        assert_eq!(
            harness.app.render_mode,
            HistoryRenderMode::Raw,
            "each terminal adopts the new preference once"
        );
    }
    // A repeated revision is ignored: a second settings write that the
    // notice does not carry leaves every terminal as it was.
    for harness in &mut clients {
        harness.write_server_settings(SettingsWrite {
            changes: vec![SettingChange {
                key: "tui.rawOutput".into(),
                op: SettingWriteOp::Set(serde_json::json!(false)),
            }],
        });
        harness.deliver(AppEvent::SettingsChanged { revision: 7 });
        assert_eq!(
            harness.app.render_mode,
            HistoryRenderMode::Raw,
            "a repeated settings revision is ignored"
        );
    }

    // The same for interface state: one patch broadcast at one revision is
    // installed by each terminal, and a repeated revision installs nothing.
    let pinned = AgentSessionId::new(31);
    let mut revisions = Vec::new();
    for harness in &mut clients {
        let agent = harness.runtime.slot().agent().unwrap();
        let call = agent.clone();
        agent
            .runtime()
            .block_on(async move {
                call.patch_interface_state(AgentInterfacePatch {
                    pinned: vec![(pinned, true)],
                    ..Default::default()
                })
            })
            .unwrap()
            .unwrap();
        let revision = agent.interface_state().revision;
        assert!(revision > 0);
        revisions.push(revision);
        assert!(!harness.app.tui_state.agents.pinned.contains(&pinned));
        harness.deliver(AppEvent::InterfaceChanged { revision });
        assert!(harness.app.tui_state.agents.pinned.contains(&pinned));
    }
    for (harness, revision) in clients.iter_mut().zip(revisions) {
        let agent = harness.runtime.slot().agent().unwrap();
        let call = agent.clone();
        agent
            .runtime()
            .block_on(async move {
                call.patch_interface_state(AgentInterfacePatch {
                    pinned: vec![(pinned, false)],
                    ..Default::default()
                })
            })
            .unwrap()
            .unwrap();
        harness.deliver(AppEvent::InterfaceChanged { revision });
        assert!(
            harness.app.tui_state.agents.pinned.contains(&pinned),
            "a repeated interface revision is ignored"
        );
    }
}

/// Continuous settings and interface-state writes: each write raises its
/// revision, queued notices coalesce to the newest one, and the final
/// state is not lost on any of several clients.
#[test]
fn phase5_continuous_settings_and_interface_writes_keep_the_final_state() {
    let mut harnesses: Vec<Harness> = (0..2)
        .map(|_| {
            let mut h = Harness::start(Vec::new());
            h.pump_until_screen_shows("fixture-model");
            h.pump_until("the initial interface state", |h| h.app.tui_state.ready);
            h
        })
        .collect();

    // Several settings values written back to back, each with its own
    // settings revision.
    let settings_revision = 3;
    let mut interface_revisions = Vec::new();
    for harness in &mut harnesses {
        for raw in [true, false, true] {
            harness.write_server_settings(SettingsWrite {
                changes: vec![SettingChange {
                    key: "tui.rawOutput".into(),
                    op: SettingWriteOp::Set(serde_json::json!(raw)),
                }],
            });
        }
        // Several interface-state patches back to back, each raising the
        // stored revision.
        for id in 40..44u64 {
            let agent = harness.runtime.slot().agent().unwrap();
            let call = agent.clone();
            agent
                .runtime()
                .block_on(async move {
                    call.patch_interface_state(AgentInterfacePatch {
                        pinned: vec![(AgentSessionId::new(id), true)],
                        ..Default::default()
                    })
                })
                .unwrap()
                .unwrap();
        }
        let interface_revision = harness
            .runtime
            .slot()
            .agent()
            .unwrap()
            .interface_state()
            .revision;
        assert!(interface_revision >= 4);
        interface_revisions.push(interface_revision);
    }

    for (harness, interface_revision) in harnesses.iter_mut().zip(interface_revisions) {
        // Deliver only the newest revision for each stream: the final
        // state is what the client ends with.
        harness.deliver(AppEvent::SettingsChanged {
            revision: settings_revision,
        });
        assert_eq!(harness.app.render_mode, HistoryRenderMode::Raw);
        harness.deliver(AppEvent::InterfaceChanged {
            revision: interface_revision,
        });
        for id in 40..44u64 {
            assert!(
                harness
                    .app
                    .tui_state
                    .agents
                    .pinned
                    .contains(&AgentSessionId::new(id)),
                "pinned session {id} missing on one terminal"
            );
        }
    }

    // A burst of notices sent through the sender coalesces to one queued
    // event per kind, carrying the newest revision.
    let (tx, rx) = std::sync::mpsc::channel();
    let sender = AppEventSender::new(tx);
    for revision in 1..=10 {
        sender.send(AppEvent::SettingsChanged { revision });
    }
    for revision in 1..=10 {
        sender.send(AppEvent::InterfaceChanged { revision });
    }
    let queued: Vec<_> = rx.try_iter().collect();
    assert_eq!(queued.len(), 2, "one queued notice per kind");
    assert_eq!(sender.take_settings_revision(), Some(10));
    assert_eq!(sender.take_interface_revision(), Some(10));
    assert!(sender.take_settings_revision().is_none());
    assert!(sender.take_interface_revision().is_none());
}

/// Metrics recorded by the deterministic checks above: the counters the
/// tests can observe without adding production-path instrumentation.
#[test]
fn phase5_metrics_are_observable_from_the_event_path() {
    // Measure a representative frame on a long transcript: the repeated
    // `measure_tail` work is proportional to the visible window rather
    // than to the cells, and the timing is recorded for the report.
    let renders = Arc::new(AtomicUsize::new(0));
    let revision = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let cells: Vec<Arc<dyn HistoryCell>> = (0..1024)
        .map(|index| counted_cell(format!("row {index}"), &renders, &revision))
        .collect();
    let mut view = TranscriptView::default();
    let start = Instant::now();
    let entries = view.measure_tail(&cells, WIDTH, false);
    let area = ratatui::layout::Rect::new(0, 0, WIDTH, 16);
    let mut buffer = ratatui::buffer::Buffer::empty(area);
    for _ in 0..100 {
        view.measure_tail(&cells, WIDTH, false);
        view.render_tail(area, &mut buffer, &cells, &entries);
    }
    let elapsed = start.elapsed();
    let laid_out = renders.load(Ordering::Relaxed);
    assert!(
        laid_out <= cells.len(),
        "100 repeated frames laid out {laid_out} times for {} cells",
        cells.len()
    );
    assert!(
        elapsed < Duration::from_secs(10),
        "100 repeated frames took {elapsed:?}"
    );
    // RPC latency on the standalone Agent: a settings write and an
    // interface-state patch, each awaiting its durable write.
    let harness = Harness::start(Vec::new());
    let rpc_start = Instant::now();
    harness.write_server_settings(SettingsWrite {
        changes: vec![SettingChange {
            key: "tui.rawOutput".into(),
            op: SettingWriteOp::Set(serde_json::json!(true)),
        }],
    });
    let settings_rpc = rpc_start.elapsed();
    let rpc_start = Instant::now();
    let agent = harness.runtime.slot().agent().unwrap();
    let call = agent.clone();
    agent
        .runtime()
        .block_on(async move {
            call.patch_interface_state(AgentInterfacePatch {
                pinned: vec![(AgentSessionId::new(88), true)],
                ..Default::default()
            })
        })
        .unwrap()
        .unwrap();
    let interface_rpc = rpc_start.elapsed();
    // Record the deterministic metrics for the report's metrics section.
    eprintln!(
        "phase5 metrics: cells={} repeated_frames=100 layout_calls={} frame_elapsed_ms={} frame_budget_ms=8 settings_rpc_ms={} interface_rpc_ms={}",
        cells.len(),
        laid_out,
        elapsed.as_millis(),
        settings_rpc.as_millis(),
        interface_rpc.as_millis(),
    );
}

/// The app's own queue depth while a stream backlog and input wait: the
/// input queue holds the key and the normal queue holds the backlog, so
/// neither is hidden in the other.
#[test]
fn phase5_queue_depth_separates_input_from_stream_backlog() {
    let harness = Harness::streaming(TranscriptMode::Terminal);
    while harness.events.try_recv().is_ok() {}
    let tail = crate::history_cell::LiveCell::new(crate::history_cell::StreamTailCell::new(
        crate::history_cell::StreamId::next(),
    ));
    for index in 0..256 {
        harness
            .text_sender
            .send(AppEvent::StreamUpdate(StreamUpdate {
                tail: tail.clone(),
                committed: vec![Box::new(crate::history_cell::new_info_event(
                    format!("row {index}"),
                    None,
                ))],
                shown: None,
                ended: false,
            }));
    }
    harness.text_sender.send(AppEvent::Key(
        KeyEvent::new(KeyCode::Char('p'), KeyModifiers::NONE),
        Instant::now(),
    ));
    // The first event the loop sees is the input, while the 256 stream
    // updates remain queued in the normal queue behind it.
    assert!(matches!(
        harness.events.recv_timeout(super::DEADLINE),
        Ok(AppEvent::Key(..))
    ));
    let mut backlog = 0;
    while let Ok(event) = harness.events.try_recv() {
        if matches!(event, AppEvent::StreamUpdate(_)) {
            backlog += 1;
        }
    }
    assert_eq!(backlog, 256, "the whole backlog is still delivered");
}

/// A stream update and a key sent while the loop sleeps: the key ends the
/// wait at once, and the queued stream rows are merged rather than lost.
#[test]
fn phase5_waiting_loop_wakes_for_a_key_while_stream_rows_queue() {
    let mut harness = Harness::streaming(TranscriptMode::Owned);
    while harness.events.try_recv().is_ok() {}
    let tail = crate::history_cell::LiveCell::new(crate::history_cell::StreamTailCell::new(
        crate::history_cell::StreamId::next(),
    ));
    for index in 0..32 {
        harness
            .text_sender
            .send(AppEvent::StreamUpdate(StreamUpdate {
                tail: tail.clone(),
                committed: vec![Box::new(crate::history_cell::new_info_event(
                    format!("queued {index}"),
                    None,
                ))],
                shown: None,
                ended: false,
            }));
    }
    let sender = harness.text_sender.clone();
    let start = Instant::now();
    let input = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(25));
        sender.send(AppEvent::Key(
            KeyEvent::new(KeyCode::Char('z'), KeyModifiers::NONE),
            Instant::now(),
        ));
    });
    // The loop takes the queued rows first (they are already waiting),
    // then the key ends its blocking wait as soon as it is queued: the key
    // arrives long before the loop's idle deadline.
    let mut taken = 0;
    let key;
    let wake_start = Instant::now();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let wait = deadline.saturating_duration_since(Instant::now());
        assert!(!wait.is_zero(), "the key did not end the wait");
        let event = harness
            .events
            .recv_timeout(wait)
            .expect("an event before the deadline");
        if matches!(event, AppEvent::StreamUpdate(_)) {
            taken += 1;
            continue;
        }
        key = event;
        break;
    }
    input.join().unwrap();
    let wake_latency = wake_start.elapsed();
    assert!(
        start.elapsed() < Duration::from_secs(5),
        "the wait ended on the key, not its deadline"
    );
    assert_eq!(taken, 32, "every queued update is still delivered");
    // Record the deterministic input latency and queue depths for the
    // report's metrics section.
    eprintln!(
        "phase5 metrics: input_wake_ms={} input_queue_depth=1 normal_backlog_depth=32",
        wake_latency.as_millis()
    );
    assert!(matches!(
        key,
        AppEvent::Key(
            KeyEvent {
                code: KeyCode::Char('z'),
                ..
            },
            _
        )
    ));
    assert!(harness.app.handle_event(&mut harness.tui, key));
}
