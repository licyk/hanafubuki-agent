use super::*;

#[test]
fn loaded_pages_share_a_summary_and_manual_disclosure_keeps_its_identity() {
    let enabled = Arc::new(AtomicBool::new(true));
    let state = TurnTools::new(enabled.clone());
    let summary = state.marker().unwrap();
    state.finish(AgentMessageId::new(1));
    assert!(summary.display_lines(80).is_empty());
    state.mount();
    state.entry();
    let ids = summary.activity_ids();
    let line = summary.display_lines(80)[0].to_string();
    assert_eq!(line, "  ▸ 1 previous message");
    enabled.store(false, Ordering::Relaxed);
    assert!(summary.activity_ids().is_empty());
    enabled.store(true, Ordering::Relaxed);
    assert!(state.marker().is_none());
    assert_eq!(ids, summary.activity_ids());
    enabled.store(false, Ordering::Relaxed);
    assert!(summary.display_lines(80).is_empty());
}

#[test]
fn a_completed_turn_names_its_local_time_and_observed_thinking() {
    use chrono::TimeZone;
    let then = Local
        .with_ymd_and_hms(2026, 12, 10, 22, 49, 0)
        .single()
        .unwrap();
    let today = then.date_naive().succ_opt().unwrap();
    let mut timing = AgentTurnTiming {
        turn_working_millis: Some(8345000),
        turn_completed_at_millis: Some(then.timestamp_millis() as u64),
        turn_thought_millis: None,
    };
    assert_eq!(
        completion_label(timing, 2, today),
        "Worked for 2h 19m 5s • Dec 10 at 22:49"
    );
    timing.turn_thought_millis = Some(5000);
    assert_eq!(
        completion_label(timing, 2, today),
        "Worked for 2h 19m 5s • Thought for 5s • Dec 10 at 22:49"
    );
}
