use super::ShutdownSignal;
use std::time::Duration;

#[tokio::test]
async fn a_stop_before_the_listener_waits_closes_admission_and_drains_accepted_work() {
    let stopping = ShutdownSignal::new();
    let in_flight = stopping.admit().unwrap();
    stopping.notify();
    tokio::time::timeout(Duration::from_secs(1), stopping.wait())
        .await
        .expect("the earlier stop is retained");
    assert!(stopping.admit().is_none());
    assert!(stopping.admitting_work());
    let cleanup = stopping.admit_cleanup();
    drop(in_flight);
    assert!(stopping.admitting_work());
    drop(cleanup);
    assert!(!stopping.admitting_work());
}

#[test]
fn force_escalates_a_drain_and_cannot_be_downgraded() {
    let signal = ShutdownSignal::local_daemon();
    signal.notify();
    assert!(!signal.is_forced());
    signal.request(super::Stop::Forced);
    signal.notify();
    assert!(signal.is_forced());
    assert!(signal.admit().is_none());
}
