use super::*;

#[test]
fn a_reopen_ignores_older_reads_and_coalesces_changes_while_loading() {
    let mut cache = StatusCache::default();
    let previous = cache.begin().unwrap();
    cache = StatusCache {
        open: Uuid::new_v4(),
        ..Default::default()
    };
    let current = cache.begin().unwrap();
    assert!(cache.accept(Read::View(previous, None)).is_none());
    assert!(cache.reading);
    for _ in 0..3 {
        assert!(cache.begin().is_none());
    }
    assert!(cache.accept(Read::View(current, None)).is_none());
    assert!(!cache.reading && cache.dirty);
}

#[test]
fn a_goal_clear_and_a_permission_change_win_over_late_defaults() {
    let mut cache = StatusCache {
        open: Uuid::new_v4(),
        permission_mode: Some(AgentPermissionMode::AutoReview),
        goal_changed: true,
        ..Default::default()
    };
    let goal = serde_json::from_str(r#"{"objective":"past","status":"active"}"#).unwrap();
    cache.accept(Read::Defaults(
        cache.open,
        Some(AgentPermissionMode::Manual),
        Some(goal),
    ));
    assert_eq!(cache.permission_mode, Some(AgentPermissionMode::AutoReview));
    assert_eq!(cache.goal, None);
}
