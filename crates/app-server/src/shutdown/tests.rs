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
    drop(in_flight);
    assert!(!stopping.admitting_work());
}
