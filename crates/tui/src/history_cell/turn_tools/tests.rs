use super::*;

#[test]
fn loaded_pages_share_a_summary_and_manual_disclosure_keeps_its_identity() {
    let enabled = Arc::new(AtomicBool::new(true));
    let state = TurnTools::new(enabled.clone());
    let summary = state.finish().unwrap();
    assert!(summary.display_lines(80).is_empty());
    state.mount();
    state.add(true);
    state.failed();
    let ids = summary.activity_ids();
    let line = summary.display_lines(80)[0].to_string();
    assert!(line.contains("1 call") && line.contains("1 edited") && line.contains("1 failed"));
    state.reopen();
    assert!(summary.activity_ids().is_empty());
    assert!(state.finish().is_none());
    assert_eq!(ids, summary.activity_ids());
    enabled.store(false, Ordering::Relaxed);
    assert!(summary.display_lines(80).is_empty());
}
