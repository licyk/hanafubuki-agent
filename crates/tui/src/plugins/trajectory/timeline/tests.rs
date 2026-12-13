use super::*;

fn entry(ordinal: u64, kind: RowKind, timing: Option<(u64, Option<u64>)>) -> Entry {
    let source = AgentSessionId::new(1);
    let mut row = TrajectoryRow::new(
        TrajectoryKey {
            source,
            ordinal,
            position: 0,
        },
        None,
        kind,
        "item",
    );
    if let Some((start, elapsed)) = timing {
        row.started_ms = Some(start);
        row.elapsed_ms = elapsed;
    }
    Entry {
        parent: None,
        children: false,
        row,
        page: Arc::new(TrajectoryPageRequest::latest(source, 8)),
    }
}

#[test]
fn a_gap_after_overlapping_calls_has_one_duration_and_unmeasured_entries_stay_untimed() {
    let rows = [
        entry(0, RowKind::User, None),
        entry(1, RowKind::Request, Some((10, Some(6)))),
        entry(2, RowKind::Tool, Some((21, Some(9)))),
        entry(3, RowKind::Tool, Some((20, Some(4)))),
        entry(4, RowKind::Request, Some((80, None))),
    ];
    let mut chart = Timeline::default();
    chart.rebuild(&rows, None);
    assert_eq!(chart.spans.len(), 5);
    chart.mode = Mode::Real;
    chart.rebuild(&rows, None);
    assert_eq!(chart.bounds, 10..81);
    assert_eq!(chart.spans.len(), 4);
    chart.mode = Mode::Active;
    chart.rebuild(&rows, None);
    assert_eq!(
        chart
            .spans
            .iter()
            .map(|s| (s.raw, s.start, s.end))
            .collect::<Vec<_>>(),
        [(1, 0, 6), (3, 6, 10), (2, 7, 16), (4, 16, 16)]
    );
}

#[test]
fn command_only_durations_remain_visible_without_occupying_a_clock_lane() {
    use hanafubuki_agent_session_types::trajectory::HistoricalTiming;

    let mut sampling = entry(0, RowKind::Request, Some((100, Some(20))));
    sampling.row.historical_timing = Some(HistoricalTiming::Activity);
    let mut command = entry(1, RowKind::Tool, None);
    command.row.elapsed_ms = Some(101);
    command.row.historical_timing = Some(HistoricalTiming::Command);
    let rows = [sampling, command];
    let mut chart = Timeline::default();
    chart.rebuild(&rows, None);
    assert_eq!(chart.spans.len(), 2);
    for mode in [Mode::Real, Mode::Active] {
        chart.mode = mode;
        chart.rebuild(&rows, None);
        assert_eq!(chart.spans.len(), 1);
        assert_eq!(chart.spans[0].raw, 0);
    }
    assert_eq!(
        summary::elapsed(&rows[0].row).as_deref(),
        Some("Activity span 20 ms")
    );
    let lines = summary::overview(&rows[1].row, 60);
    assert!(lines
        .iter()
        .any(|l| l.to_string().contains("Command time 101 ms")));
    assert!(!lines.iter().any(|l| l.to_string().contains("Started")));
}

#[test]
fn a_successful_tool_call_can_return_a_failed_exit_without_changing_the_record() {
    for kind in [RowKind::Tool, RowKind::Result] {
        let mut row = entry(1, kind, None).row;
        row.status = Some(RowStatus::Completed);
        for code in [None, Some(0)] {
            row.terminal_exit_code = code;
            assert_eq!(display_status(&row), Some(RowStatus::Completed));
        }
        row.terminal_exit_code = Some(127);
        assert_eq!(display_status(&row), Some(RowStatus::Failed));
        assert!(summary::short(&row)
            .to_string()
            .contains("Failed  exit 127"));
        assert_eq!(row.status, Some(RowStatus::Completed));
        row.status = Some(RowStatus::Cancelled);
        assert_eq!(display_status(&row), Some(RowStatus::Cancelled));
    }
}

#[test]
fn selection_survives_prepending_and_zoom_pan_stay_inside_the_projection() {
    let rows: Vec<_> = (0..12).map(|n| entry(n, RowKind::User, None)).collect();
    let mut chart = Timeline::default();
    chart.rebuild(&rows[3..], None);
    chart.select(&rows[3..], 4, 2, false);
    chart.rebuild(&rows, None);
    assert!(chart.contains(5) && chart.contains(7) && !chart.contains(4));
    chart.zoom(true, Some(6));
    assert_eq!(chart.domain(), 3..9);
    chart.pan(false);
    assert_eq!(chart.domain(), 1..7);
    chart.pan(false);
    assert_eq!(chart.domain(), 0..6);
    chart.zoom(false, None);
    assert_eq!(chart.domain(), chart.bounds);
}
