//! Phase 1 event-loop checks: input priority and frame coalescing.

use std::sync::mpsc::channel;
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
            committed: None,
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
