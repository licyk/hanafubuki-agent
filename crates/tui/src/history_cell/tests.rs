// Modified from OpenAI Codex rust-v0.93.0 (Apache-2.0).

use hanafubuki_agent::AgentTaskPlanSnapshot;

use super::*;
use crate::user_message::UserMessage;

fn render_lines(lines: &[Line<'static>]) -> Vec<String> {
    lines
        .iter()
        .map(|line| {
            line.spans
                .iter()
                .map(|span| span.content.as_ref())
                .collect::<String>()
        })
        .collect()
}

fn new_plan_update(snapshot: &AgentTaskPlanSnapshot) -> PlanUpdateCell {
    PlanUpdateCell::from_tool(
        next_activity_id("plan:"),
        snapshot.explanation.clone(),
        snapshot.plan.clone(),
    )
}

fn plan(explanation: Option<&str>, steps: &[(&str, &str)]) -> AgentTaskPlanSnapshot {
    serde_json::from_value(serde_json::json!({
        "turnId": 1,
        "generation": 1,
        "revision": 1,
        "explanation": explanation,
        "plan": steps
            .iter()
            .map(|(step, status)| serde_json::json!({"step": step, "status": status}))
            .collect::<Vec<_>>(),
        "updatedAt": 0,
    }))
    .unwrap()
}

#[test]
fn user_history_cell_wraps_and_prefixes_each_line_snapshot() {
    let cell = new_user_prompt(&"one two three four five six seven".into());
    // Small width to force wrapping more clearly.
    let lines = cell.display_lines(12);
    insta::assert_snapshot!(render_lines(&lines).join("\n"));
}

#[test]
fn plan_update_with_note_and_wrapping_snapshot() {
    // Long explanation forces wrapping; include long step text to verify step wrapping and alignment.
    let update = plan(
        Some("I’ll update Grafana call error handling by adding retries and clearer messages when the backend is unreachable."),
        &[
            ("Investigate existing error paths and logging around HTTP timeouts", "completed"),
            ("Harden Grafana client error handling with retry/backoff and user‑friendly messages", "in_progress"),
            ("Add tests for transient failure scenarios and surfacing to the UI", "pending"),
        ],
    );
    let lines = new_plan_update(&update).display_lines(32);
    insta::assert_snapshot!(render_lines(&lines).join("\n"));
}

#[test]
fn plan_update_without_note_snapshot() {
    let update = plan(
        None,
        &[
            ("Define error taxonomy", "in_progress"),
            ("Implement mapping to user messages", "pending"),
        ],
    );
    let lines = new_plan_update(&update).display_lines(40);
    insta::assert_snapshot!(render_lines(&lines).join("\n"));
}

#[test]
fn session_header_names_the_model_and_the_directory() {
    let cell = SessionHeaderHistoryCell::new(
        "fixture-model".to_string(),
        "/home/someone/project".to_string(),
        "0.1.0",
    );
    let lines = render_lines(&cell.display_lines(48));
    insta::assert_snapshot!(lines.join("\n"));
}

#[test]
fn session_header_shows_a_model_and_a_directory_changed_after_it_was_made() {
    let cell = SessionHeaderHistoryCell::new(
        "fixture-model".to_string(),
        "/home/someone/project".to_string(),
        "0.1.0",
    );
    let before = cell.revision();
    cell.set_model("glm-5-turbo".to_string());
    cell.set_directory("/tmp".to_string());
    let rendered = render_lines(&cell.display_lines(48)).join("\n");
    assert!(rendered.contains("glm-5-turbo"), "{rendered}");
    assert!(rendered.contains("/tmp"), "{rendered}");
    assert!(!rendered.contains("fixture-model"), "{rendered}");
    // The revision moves so the previous layout is not reused.
    assert_ne!(cell.revision(), before);
}

#[test]
fn session_header_wraps_the_update_and_keeps_it_in_raw_output() {
    let cell = SessionHeaderHistoryCell::new(
        "模型-with-reasoning".to_string(),
        "/home/someone/project".to_string(),
        "0.1.0",
    );
    cell.set_update_notice(Some(crate::update_notice::TuiUpdateNotice {
        version: "0.3.0".to_string(),
        action: "cargo install --locked hanafubuki-agent-cli".to_string(),
    }));
    for width in [80, 36, 20] {
        let lines = cell.display_lines(width);
        assert!(lines.iter().all(|line| line.width() <= width as usize));
        insta::assert_snapshot!(
            format!("session_header_update_{width}"),
            render_lines(&lines).join("\n")
        );
    }
    assert!(render_lines(&cell.raw_lines())
        .join("\n")
        .contains("Update available: 0.3.0 · cargo install --locked hanafubuki-agent-cli"));
}

#[test]
fn the_separator_says_how_long_the_turn_worked() {
    let lines = render_lines(&TurnCompletionSummary::new(Some(75), None, None).display_lines(24));
    assert_eq!(lines, vec!["─ Worked for 1m 15s ────"]);
}

#[test]
fn the_separator_says_how_long_the_turn_thought_when_it_did() {
    let thought = Some(std::time::Duration::from_millis(20_790));
    let separator = TurnCompletionSummary::new(Some(25), thought, None);
    let lines = render_lines(&separator.display_lines(44));
    assert_eq!(lines, vec!["─ Worked for 25s · thought for 20.7s ───────"]);
    assert_eq!(
        render_lines(&separator.raw_lines()),
        vec!["Worked for 25s · thought for 20.7s"]
    );
}

#[test]
fn a_long_plan_keeps_its_note_and_previews_five_rows_in_order() {
    let update = plan(
        Some("Reordered."),
        &[
            ("Read the code", "completed"),
            ("Write the tests", "pending"),
            ("Fix the bug", "in_progress"),
            ("Update the docs", "pending"),
            ("Release", "pending"),
            ("Verify", "pending"),
        ],
    );
    let cell = new_plan_update(&update);
    assert_eq!(
        render_lines(&cell.compact_lines(40)),
        vec![
            "• Updated Plan · 1/6 complete",
            "  └ Reordered.",
            "    ✔ Read the code",
            "    □ Write the tests",
            "    □ Fix the bug",
            "    □ Update the docs",
            "    □ Release",
        ]
    );
    assert_eq!(
        cell.activity_disclosure(40),
        Some(ActivityDisclosure::Generic)
    );
    let expanded = render_lines(&cell.expanded_lines(40));
    assert_eq!(expanded.len(), 8, "{expanded:?}");
    assert!(expanded.contains(&"  └ Reordered.".to_string()));
    assert!(cell.activity_ids()[0].starts_with("plan:"));
}

#[test]
fn a_wrapped_plan_counts_display_rows_and_a_note_alone_does_not_hide_details() {
    let update = plan(
        Some("Explanation is always visible."),
        &[(
            "one two three four five six seven eight nine ten eleven twelve",
            "pending",
        )],
    );
    let cell = new_plan_update(&update);
    let compact = cell.compact_lines(16);
    let expanded = cell.display_lines(16);
    let note_rows = 3;
    assert_eq!(compact.len(), 1 + note_rows + 5);
    assert_eq!(compact, expanded[..compact.len()]);
    assert_eq!(
        cell.activity_disclosure(16),
        Some(ActivityDisclosure::Generic)
    );
    assert_eq!(cell.activity_disclosure(100), None);
    assert_eq!(cell.compact_lines(100), cell.display_lines(100));
}

#[test]
fn a_short_plan_without_a_note_has_nothing_more_to_show() {
    let update = plan(
        None,
        &[
            ("Read the code", "completed"),
            ("Fix the bug", "in_progress"),
            ("Release", "pending"),
        ],
    );
    let cell = new_plan_update(&update);
    assert_eq!(cell.activity_disclosure(40), None);
    assert_eq!(
        render_lines(&cell.compact_lines(40)),
        render_lines(&cell.display_lines(40))
    );
}

#[test]
fn a_message_of_yours_over_twelve_rows_has_a_control() {
    let long: Vec<String> = (1..=14).map(|n| format!("line {n}")).collect();
    let cell = new_user_prompt(&UserMessage::from_text(long.join("\n")));
    let compact = render_lines(&cell.compact_lines(40));
    // The blank padding, twelve rows, the blank padding.
    assert_eq!(compact.len(), 14, "{compact:?}");
    assert_eq!(compact[12], "  line 12");
    assert_eq!(
        cell.activity_disclosure(40),
        Some(ActivityDisclosure::OutputLines(2))
    );
    assert_eq!(cell.display_lines(40).len(), 16);
    let short = new_user_prompt(&"one\ntwo".into());
    assert_eq!(short.activity_disclosure(40), None);
    assert_ne!(cell.activity_ids(), short.activity_ids());
}

/// A `WakeEvents` item replayed: the heading, then each event's line.
#[test]
fn background_updates_list_each_event_snapshot() {
    let cell = new_background_updates(
        vec![
        "Sub-agent `explore_api` (agent id 41) completed: The API has three endpoints.".to_string(),
        "Terminal session 12 (`cargo test`) exited with code 101 after 252 seconds: running 3 tests"
            .to_string(),
    ]
        .into_iter()
        .map(hanafubuki_agent_client_types::AgentBackgroundUpdate::Summary)
        .collect(),
    );
    insta::assert_snapshot!(render_lines(&cell.display_lines(120)).join(
        "
"
    ));
}

/// An ended preview keeps the time it ran and stops counting: nothing lays
/// it out again for its clock, and its header reads the same every frame.
#[test]
fn an_ended_patch_preview_stops_its_clock() {
    let preview = crate::test_support::patch_preview(vec![crate::test_support::patch_file(
        "update",
        "src/lib.rs",
        None,
        "-old\n+new",
    )]);
    let mut cell = PatchPreviewCell::new(
        "call-1".to_string(),
        preview,
        TurnTools::new(Default::default()),
    );
    assert!(cell.transcript_animation_tick().is_some());
    cell.finish();
    assert_eq!(cell.transcript_animation_tick(), None);
    let ended = render_lines(&cell.display_lines(80));
    assert!(
        ended[0].starts_with("• Previewing src/lib.rs (+1 -1) · "),
        "{ended:#?}"
    );
    // A quarter of a second later, measured on the caller's clock, the
    // ended preview prints the same lines.
    let later = std::time::Instant::now() + std::time::Duration::from_millis(250);
    assert_eq!(render_lines(&cell.display_lines_at(80, later)), ended);
}
