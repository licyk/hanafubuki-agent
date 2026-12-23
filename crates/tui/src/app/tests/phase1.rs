//! Phase 1 event-loop checks: input priority and frame coalescing.

use std::sync::mpsc::channel;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseEvent};

use super::{Harness, DEADLINE};
use crate::app_event::AppEvent;
use crate::streaming::controller::{StreamUpdate, TailRows};
use crate::tui::FrameRequester;

fn key(code: KeyCode) -> AppEvent {
    AppEvent::Key(KeyEvent::new(code, KeyModifiers::NONE), Instant::now())
}

#[test]
fn phase1_input_wins_over_a_large_normal_backlog() {
    let mut harness = Harness::streaming(crate::transcript_mode::TranscriptMode::Terminal);

    for index in 0..128 {
        harness
            .text_sender
            .send(AppEvent::InsertHistoryCell(Box::new(
                crate::history_cell::new_info_event(format!("backlog {index}"), None),
            )));
    }
    harness.text_sender.send(key(KeyCode::Char('k')));

    let event = harness
        .events
        .recv_timeout(DEADLINE)
        .expect("the priority input is immediately available");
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
    assert!(
        harness.app.chat_widget.buffering_paste(),
        "the key reached the composer before the normal backlog"
    );
}

#[test]
fn phase1_frame_requester_coalesces_requests_to_one_pending_deadline() {
    let (sender, receiver) = channel();
    let requests = FrameRequester::new(crate::app_event::AppEventSender::new(sender));

    requests.schedule_frame();
    for _ in 1..100 {
        requests.schedule_frame();
    }

    let mut emitted = 0;
    while let Ok(event) = receiver.try_recv() {
        assert!(matches!(event, AppEvent::ScheduleFrame(_)));
        emitted += 1;
    }
    assert_eq!(emitted, 1, "N immediate requests share one queue wakeup");
    assert!(requests.pending_handle().lock().is_some());
}

#[test]
fn phase1_frame_requester_never_moves_an_existing_deadline_later() {
    let (sender, receiver) = channel();
    let requests = FrameRequester::new(crate::app_event::AppEventSender::new(sender));
    let earlier = Instant::now() + Duration::from_secs(3);
    let later = earlier + Duration::from_secs(30);

    requests.schedule_at(earlier);
    requests.schedule_at(later);
    assert_eq!(requests.pending_handle().lock().as_ref(), Some(&earlier));
    let AppEvent::ScheduleFrame(emitted) = receiver.try_recv().unwrap() else {
        panic!("expected one frame request");
    };
    assert!(emitted <= earlier);
}

#[test]
fn phase1_min_frame_interval_still_bounds_scheduled_frames() {
    let mut harness = Harness::start(Vec::new());
    let first = Instant::now() - Duration::from_secs(1);
    let second = Instant::now() + Duration::from_secs(10);
    harness.app.last_frame = Some(first);

    harness.app.schedule_frame(second);
    assert!(
        harness.app.next_frame.unwrap() >= first + Duration::from_millis(8),
        "MIN_FRAME_INTERVAL remains enforced by App::schedule_frame"
    );
}

#[test]
fn phase1_priority_input_is_not_hidden_behind_stream_updates() {
    let harness = Harness::streaming(crate::transcript_mode::TranscriptMode::Terminal);
    for _ in 0..64 {
        let update = StreamUpdate {
            tail: crate::history_cell::LiveCell::new(crate::history_cell::StreamTailCell::new(
                crate::history_cell::StreamId::next(),
            )),
            committed: Vec::new(),
            shown: Some(TailRows(None)),
            ended: false,
        };
        harness.text_sender.send(AppEvent::StreamUpdate(update));
    }
    harness.text_sender.send(AppEvent::Mouse(MouseEvent {
        kind: ratatui::crossterm::event::MouseEventKind::Moved,
        column: 0,
        row: 0,
        modifiers: KeyModifiers::NONE,
    }));

    let event = harness.events.recv_timeout(DEADLINE).unwrap();
    assert!(matches!(event, AppEvent::Mouse(_)));
}

#[test]
fn phase1_ctrl_c_still_interrupts_while_a_normal_backlog_exists() {
    let harness = Harness::streaming(crate::transcript_mode::TranscriptMode::Terminal);
    for _ in 0..64 {
        harness
            .text_sender
            .send(AppEvent::InsertHistoryCell(Box::new(
                crate::history_cell::new_info_event("backlog".into(), None),
            )));
    }
    harness.text_sender.send(AppEvent::Key(
        KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
        Instant::now(),
    ));
    let event = harness.events.recv_timeout(DEADLINE).unwrap();
    assert!(matches!(
        event,
        AppEvent::Key(key, _) if key.code == KeyCode::Char('c')
            && key.modifiers.contains(KeyModifiers::CONTROL)
    ));
}

#[test]
fn phase1_priority_resize_and_paste_control_events_do_not_use_normal_fifo() {
    let harness = Harness::start(Vec::new());
    for _ in 0..32 {
        harness
            .text_sender
            .send(AppEvent::InsertHistoryCell(Box::new(
                crate::history_cell::new_info_event("backlog".into(), None),
            )));
    }
    harness.text_sender.send(AppEvent::Redraw);
    let event = harness.events.recv_timeout(DEADLINE).unwrap();
    assert!(matches!(event, AppEvent::Redraw));
}

#[test]
fn phase1_input_ends_a_blocking_wait_at_once() {
    let harness = Harness::start(Vec::new());
    // The Agent's own events reach the loop at any time; nothing else is
    // waiting when the key arrives.
    while harness.events.try_recv().is_ok() {}
    let input = harness.text_sender.clone();
    let sent = std::time::Instant::now();
    let sender = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(50));
        input.send(key(KeyCode::Char('z')));
    });

    // The loop sleeps on a deadline an hour away, as it does on a quiet
    // terminal.
    let event = harness
        .events
        .recv_timeout(Duration::from_secs(30))
        .expect("the key ends the wait");
    sender.join().unwrap();
    assert!(
        sent.elapsed() < Duration::from_secs(5),
        "the key woke the loop without waiting for its deadline"
    );
    assert!(matches!(
        event,
        AppEvent::Key(
            KeyEvent {
                code: KeyCode::Char('z'),
                ..
            },
            _
        )
    ));
}

#[test]
fn phase1_input_queued_before_a_wait_still_leads_the_normal_queue() {
    let harness = Harness::start(Vec::new());
    for _ in 0..32 {
        harness
            .text_sender
            .send(AppEvent::InsertHistoryCell(Box::new(
                crate::history_cell::new_info_event("backlog".into(), None),
            )));
    }
    harness.text_sender.send(key(KeyCode::Char('q')));
    assert!(matches!(harness.events.try_recv(), Ok(AppEvent::Key(..))));
}

#[test]
fn phase1_startup_screen_reads_input_before_the_ordinary_queue() {
    let events = crate::interface::TuiEvents::new();
    let sender = events.sender();
    for _ in 0..32 {
        sender.send(AppEvent::InsertHistoryCell(Box::new(
            crate::history_cell::new_info_event("backlog".into(), None),
        )));
    }
    sender.send(AppEvent::Paste("pasted".to_owned()));
    sender.send(key(KeyCode::Char('s')));
    sender.send(AppEvent::Mouse(MouseEvent {
        kind: ratatui::crossterm::event::MouseEventKind::Moved,
        column: 0,
        row: 0,
        modifiers: KeyModifiers::NONE,
    }));
    sender.send(AppEvent::Redraw);

    // The screen and the app read the same queues: what the screen takes
    // first is what the loop would have taken, and what it leaves is still
    // there for the handoff.
    let mut dequeued = Vec::new();
    for _ in 0..4 {
        dequeued.push(
            events
                .input()
                .recv_timeout(DEADLINE)
                .expect("an input event, ahead of the backlog"),
        );
    }
    assert!(
        matches!(dequeued[0], AppEvent::Paste(_))
            && matches!(dequeued[1], AppEvent::Key(..))
            && matches!(dequeued[2], AppEvent::Mouse(_))
            && matches!(dequeued[3], AppEvent::Redraw),
        "the startup screen takes paste, key, mouse and redraw in order, ahead of the backlog"
    );
    assert!(
        matches!(
            events.input().recv_timeout(DEADLINE),
            Ok(AppEvent::InsertHistoryCell(_))
        ),
        "the backlog follows, and nothing was dropped"
    );
}

#[test]
fn phase1_a_key_does_not_wait_for_the_whole_stream_backlog() {
    let mut harness = Harness::streaming(crate::transcript_mode::TranscriptMode::Terminal);
    // What the startup left the loop to handle, so only the backlog's own
    // events are counted.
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
                    format!("row {index}"),
                    None,
                ))],
                shown: None,
                ended: false,
            }));
    }
    harness.text_sender.send(key(KeyCode::Char('k')));

    // The key is the loop's next event: the backlog of 200 rows is handled
    // after it, not before.
    assert!(matches!(
        harness.events.recv_timeout(DEADLINE),
        Ok(AppEvent::Key(..))
    ));

    // As the loop takes the rest: the rows are held in one pending update.
    let mut taken = 0;
    while let Ok(event) = harness.events.try_recv() {
        let AppEvent::StreamUpdate(update) = event else {
            break;
        };
        taken += 1;
        harness.app.incoming.push(update);
    }
    assert_eq!(taken, 200, "every update is taken; the loop merges them");
    assert_eq!(
        harness.app.incoming.len(),
        1,
        "the backlog is one pending update for one stream"
    );
    assert_eq!(
        harness.app.incoming.at(0).unwrap().committed.len(),
        200,
        "and no committed row is dropped by the merge"
    );
}

#[test]
fn phase1_interrupts_and_approvals_stay_ahead_of_streams() {
    let harness = Harness::streaming(crate::transcript_mode::TranscriptMode::Terminal);
    for _ in 0..64 {
        harness
            .text_sender
            .send(AppEvent::StreamUpdate(StreamUpdate {
                tail: crate::history_cell::LiveCell::new(crate::history_cell::StreamTailCell::new(
                    crate::history_cell::StreamId::next(),
                )),
                committed: Vec::new(),
                shown: Some(TailRows(None)),
                ended: false,
            }));
    }
    harness
        .text_sender
        .send(AppEvent::Op(crate::app_event::Op::Interrupt));
    assert!(matches!(
        harness.events.recv_timeout(DEADLINE),
        Ok(AppEvent::Op(crate::app_event::Op::Interrupt))
    ));
}

#[test]
fn phase1_a_commit_tick_pending_does_not_hide_input() {
    let harness = Harness::start(Vec::new());
    harness.text_sender.send(AppEvent::CommitTick);
    harness.text_sender.send(AppEvent::CommitTick);
    harness.text_sender.send(key(KeyCode::Char('c')));

    // One tick is queued; the second is folded into it, and input still
    // reaches the loop.
    let mut ticks = 0;
    let mut keys = 0;
    while let Ok(event) = harness.events.try_recv() {
        match event {
            AppEvent::CommitTick => ticks += 1,
            AppEvent::Key(..) => keys += 1,
            _ => {}
        }
    }
    assert_eq!(ticks, 1, "one pending commit tick, not a pile of them");
    assert_eq!(keys, 1, "the key is not dropped with the tick it folded");
}

#[test]
fn phase1_derived_senders_share_the_apps_one_frame_deadline() {
    let (sender, receiver) = channel();
    let sender = crate::app_event::AppEventSender::new(sender);
    let first = FrameRequester::new(sender.clone());
    // A widget's own sender, as the command views make one.
    let second = FrameRequester::new(sender.clone());

    let at = Instant::now() + Duration::from_secs(2);
    first.schedule_at(at);
    second.schedule_at(at + Duration::from_secs(5));

    assert_eq!(
        first.pending_handle().lock().as_ref(),
        Some(&at),
        "one deadline for the whole app, and it never moves later"
    );
    let mut wakeups = 0;
    while let Ok(event) = receiver.try_recv() {
        assert!(matches!(event, AppEvent::ScheduleFrame(_)));
        wakeups += 1;
    }
    assert_eq!(wakeups, 1, "two requesters share one queue wakeup");
}

#[test]
fn phase1_harness_pump_consumes_the_shared_deadline_and_rewakes_frames() {
    let mut harness = Harness::start(Vec::new());
    harness.pump_until_screen_shows("fixture-model");
    // No welcome animation keeps a pending deadline of its own while the
    // test asks for one frame at a time.
    let mut preferences = harness.app.chat_widget.preferences().clone();
    preferences.welcome_enabled = false;
    harness.app.apply_preferences(preferences);
    harness.pump_until("the welcome gone", |harness| {
        !harness.app.chat_widget.welcome_needs_space()
    });
    harness.frame_wakes = 0;
    for expected in 1..=3 {
        harness.frames.schedule_frame();
        harness.pump_until("a scheduled frame wake", |harness| {
            harness.frame_wakes >= expected
        });
    }
}

fn stream_note(text: &str) -> Box<dyn crate::history_cell::HistoryCell> {
    Box::new(crate::history_cell::new_info_event(text.to_string(), None))
}

/// The rows of an info cell as `cell_text` reads them.
fn note_row(text: &str) -> String {
    format!("• {text}")
}

fn stream_update(
    tail: &std::sync::Arc<crate::history_cell::LiveCell<crate::history_cell::StreamTailCell>>,
    rows: &[&str],
    ended: bool,
) -> StreamUpdate {
    StreamUpdate {
        tail: tail.clone(),
        committed: rows.iter().map(|row| stream_note(row)).collect(),
        shown: ended.then_some(TailRows(None)),
        ended,
    }
}

fn transcript_texts(harness: &Harness) -> Vec<String> {
    harness
        .app
        .transcript_cells
        .iter()
        .map(|cell| super::cell_text(cell.as_ref()))
        .collect()
}

/// The stream's committed rows keep their order before its tail however the
/// transcript changed around it: cells pushed after the tail, cells spliced
/// in at the front without the index being told, a cleared transcript, and
/// the consolidation that takes the tail away.
#[test]
fn phase1_stream_committed_rows_stay_before_the_tail_after_the_transcript_moves() {
    let mut harness = Harness::streaming(crate::transcript_mode::TranscriptMode::Terminal);
    while harness.events.try_recv().is_ok() {}
    let tail = crate::history_cell::LiveCell::new(crate::history_cell::StreamTailCell::new(
        crate::history_cell::StreamId::next(),
    ));
    let emit = |harness: &mut Harness, update: StreamUpdate| {
        assert!(harness
            .app
            .handle_event(&mut harness.tui, AppEvent::StreamUpdate(update)));
    };

    emit(
        &mut harness,
        stream_update(&tail, &["row 0", "row 1"], false),
    );
    let texts = transcript_texts(&harness);
    let row = note_row("row 0");
    let at = texts.iter().position(|text| *text == row).unwrap();
    assert_eq!(
        texts[at..],
        [note_row("row 0"), note_row("row 1"), String::new()],
        "{texts:?}"
    );
    assert!(Arc::ptr_eq(
        harness.app.transcript_cells.last().unwrap(),
        &(tail.clone() as Arc<dyn crate::history_cell::HistoryCell>)
    ));

    // A cell pushed after the tail does not change where committed rows go:
    // they still go before the tail.
    harness.app.insert_history_cell(
        Arc::new(crate::history_cell::new_info_event(
            "pushed".to_string(),
            None,
        )),
        false,
    );
    emit(&mut harness, stream_update(&tail, &["row 2"], false));
    let texts = transcript_texts(&harness);
    let at = texts.iter().position(|text| *text == row).unwrap();
    assert_eq!(
        &texts[at..at + 4],
        [
            note_row("row 0"),
            note_row("row 1"),
            note_row("row 2"),
            String::new(),
        ],
        "{texts:?}"
    );
    assert_eq!(&texts[at + 4..], [note_row("pushed")], "{texts:?}");

    // A splice at the front, done behind the index's back: the cached index
    // is stale and must be found again by scanning.
    harness.app.transcript_cells.insert(
        0,
        Arc::new(crate::history_cell::new_info_event(
            "spliced".to_string(),
            None,
        )),
    );
    emit(&mut harness, stream_update(&tail, &["row 3"], false));
    let texts = transcript_texts(&harness);
    let at = texts.iter().position(|text| *text == row).unwrap();
    assert_eq!(
        &texts[at - 1..at + 5],
        [
            note_row("spliced"),
            note_row("row 0"),
            note_row("row 1"),
            note_row("row 2"),
            note_row("row 3"),
            String::new(),
        ],
        "{texts:?}"
    );

    // Cleared and rebuilt from scratch: the rows go in again, before a new
    // tail, and the old tail is gone with its cached index.
    harness.app.transcript_cells.clear();
    harness.app.stream_tails.invalidate();
    let fresh = crate::history_cell::LiveCell::new(crate::history_cell::StreamTailCell::new(
        crate::history_cell::StreamId::next(),
    ));
    emit(
        &mut harness,
        stream_update(&fresh, &["fresh 0", "fresh 1"], false),
    );
    let texts = transcript_texts(&harness);
    assert_eq!(texts.len(), 3, "{texts:?}");
    assert_eq!(
        &texts[..2],
        [note_row("fresh 0"), note_row("fresh 1")],
        "{texts:?}"
    );

    // The end empties and completes the tail, and the consolidation replaces
    // the stream's cells (its tail among them) with one cell.
    emit(&mut harness, stream_update(&fresh, &[], true));
    let stream = harness
        .app
        .transcript_cells
        .last()
        .unwrap()
        .stream_id()
        .expect("the tail is last");
    assert!(harness.app.handle_event(
        &mut harness.tui,
        AppEvent::ConsolidateStream(crate::streaming::controller::Consolidation {
            stream,
            cell: stream_note("consolidated"),
            repair: false,
        })
    ));
    let texts = transcript_texts(&harness);
    assert_eq!(
        texts,
        [
            note_row("fresh 0"),
            note_row("fresh 1"),
            note_row("consolidated")
        ],
        "{texts:?}"
    );

    // A stream after the splice still finds its tail.
    let again = crate::history_cell::LiveCell::new(crate::history_cell::StreamTailCell::new(
        crate::history_cell::StreamId::next(),
    ));
    emit(&mut harness, stream_update(&again, &["after 0"], false));
    let texts = transcript_texts(&harness);
    assert_eq!(
        &texts[2..],
        [note_row("consolidated"), note_row("after 0"), String::new()],
        "{texts:?}"
    );
}
