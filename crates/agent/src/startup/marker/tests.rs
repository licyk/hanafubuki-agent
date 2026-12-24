//! The crash-loop marker does not count a start whose run ended in a fatal
//! panic: every fatal panic is on a thread that is not the Agent's.

use super::*;

fn document(unfinished_starts: u32, attempt: Option<(u32, u64)>) -> StartMarkerDocument {
    StartMarkerDocument {
        unfinished_starts,
        pending: Vec::new(),
        last_attempt: attempt.map(|(pid, at_unix_millis)| StartAttempt {
            pid,
            at_unix_millis,
        }),
    }
}

fn crash(pid: u32, at_unix_millis: u64) -> CrashRecord {
    CrashRecord {
        pid,
        at_unix_millis,
        thread: "tauri-main".to_string(),
        location: "src/somewhere.rs:1:1".to_string(),
        message: "not the Agent".to_string(),
    }
}

#[test]
fn a_daemon_handoff_waits_for_the_old_runtime_even_after_a_successful_start() {
    use std::sync::mpsc;
    use std::time::Duration;

    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("start-marker.json");
    let pid = std::process::id();
    let marker = AgentStartMarker::new(file.clone());
    marker.record_attempt().unwrap();
    marker.finish();
    assert!(marker.read_document().pending.is_empty());

    // Another process sharing this directory remains running throughout.
    let other = file.with_extension("owners").join(format!("{pid}0-1.lock"));
    let _other = FileLock::exclusive(&other).unwrap();
    let (started, ready) = mpsc::channel();
    let (done, finished) = mpsc::channel();
    let join = std::thread::spawn(move || {
        started.send(()).unwrap();
        done.send(AgentStartMarker::wait_for_daemon_shutdown(&file, pid))
            .unwrap();
    });
    ready.recv().unwrap();
    assert!(matches!(
        finished.recv_timeout(Duration::from_millis(100)),
        Err(mpsc::RecvTimeoutError::Timeout)
    ));
    drop(marker);
    finished
        .recv_timeout(Duration::from_secs(5))
        .unwrap()
        .unwrap();
    join.join().unwrap();
}

#[test]
fn simultaneous_starts_do_not_count_as_crashes_or_clear_each_other() {
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("start-marker.json");
    let markers = (0..4)
        .map(|_| AgentStartMarker::new(file.clone()))
        .collect::<Vec<_>>();
    for marker in &markers {
        marker.record_attempt().unwrap();
    }
    assert_eq!(markers[0].unfinished_starts(), 0);
    markers[0].finish();
    assert_eq!(markers[0].read_document().pending.len(), 3);
    drop(markers);
    let next = AgentStartMarker::new(file);
    assert_eq!(next.unfinished_starts(), 3);
    assert_eq!(
        next.disabled_reason(true),
        Some(AgentDisabledReason::CrashLoop)
    );
    next.reset().unwrap();
    assert_eq!(next.unfinished_starts(), 0);
}

#[test]
fn a_started_attempt_whose_host_was_killed_is_not_an_unfinished_start() {
    let directory = tempfile::tempdir().unwrap();
    let file = directory.path().join("start-marker.json");
    let marker = AgentStartMarker::new(file.clone());
    marker.record_attempt().unwrap();
    // The Agent reached `Running`, then the host died (a rebuild, a force
    // quit) before the settle time: the attempt is left, its owner's lock
    // released, but it was a started Agent.
    marker.mark_started().unwrap();
    drop(marker);
    assert_eq!(AgentStartMarker::new(file).unfinished_starts(), 0);
}

#[test]
fn a_run_that_ended_in_a_fatal_panic_does_not_count_its_start() {
    let marked = document(2, Some((41, 1_000)));
    assert_eq!(counted_starts(&marked, None), 2);
    // The run that recorded the attempt died in a fatal panic after it.
    assert_eq!(counted_starts(&marked, Some(&crash(41, 1_000))), 1);
    assert_eq!(counted_starts(&marked, Some(&crash(41, 5_000))), 1);
    // A crash of another run, or one before the attempt, is not this one's.
    assert_eq!(counted_starts(&marked, Some(&crash(42, 5_000))), 2);
    assert_eq!(counted_starts(&marked, Some(&crash(41, 999))), 2);
    // A marker without an attempt (cleared, or written before attempts were
    // recorded) pairs with nothing.
    assert_eq!(
        counted_starts(&document(3, None), Some(&crash(41, 5_000))),
        3
    );
    assert_eq!(
        counted_starts(&document(0, Some((41, 1_000))), Some(&crash(41, 5_000))),
        0
    );
}

#[test]
fn the_marker_reads_the_crash_record_it_was_given() {
    let directory = tempfile::tempdir().unwrap();
    let marker_file = directory.path().join("start-marker.json");
    let record = directory.path().join("crash-record.json");
    let marker = AgentStartMarker::new(marker_file.clone()).with_crash_record(record.clone());
    for _ in 0..CRASH_LOOP_STARTS {
        AgentStartMarker::new(marker_file.clone())
            .record_attempt()
            .unwrap();
    }
    assert_eq!(
        marker.disabled_reason(true),
        Some(AgentDisabledReason::CrashLoop)
    );

    // This run (the one that recorded the last attempt) ended in a fatal
    // panic the hook recorded.
    let at = u64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis(),
    )
    .unwrap();
    std::fs::write(
        &record,
        serde_json::json!({
            "pid": std::process::id(),
            "atUnixMillis": at + 1,
            "thread": "main",
            "location": "src/lib.rs:1:1",
            "message": "a fatal panic outside the Agent",
        })
        .to_string(),
    )
    .unwrap();

    assert_eq!(marker.unfinished_starts(), CRASH_LOOP_STARTS - 1);
    assert_eq!(marker.disabled_reason(true), None);
    // Without the record, the same marker would keep the Agent off.
    assert_eq!(
        AgentStartMarker::new(marker_file).disabled_reason(true),
        Some(AgentDisabledReason::CrashLoop)
    );
}
