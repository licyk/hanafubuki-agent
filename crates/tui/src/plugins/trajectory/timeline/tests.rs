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
