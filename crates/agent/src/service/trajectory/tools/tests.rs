use super::*;
use crate::trajectory::records::{ActivitySpan, Header};
use hanafubuki_agent_kernel::AgentHistoryItemId;
use serde_json::json;

#[test]
fn an_older_command_duration_has_no_invented_start_and_yields_to_its_activity() {
    let key = TrajectoryKey {
        source: crate::AgentSessionId::new(1),
        ordinal: 10,
        position: 0,
    };
    let item_id = AgentHistoryItemId::new(7);
    let output = crate::ToolOutput::structured(
        json!({"type":"unified_exec","exitCode":0,"wallTimeMs":101}),
        false,
    );
    let read = |id| {
        let mut row = TrajectoryRow::new(key, None, RowKind::Result, "Tool result");
        row.item_id = Some(item_id);
        row.call_id = Some("command".into());
        describe_result(&mut row, &output);
        let span = ActivitySpan {
            started_ms: 5,
            elapsed_ms: 120,
        };
        let header = Header {
            tool_spans: vec![(id, span)],
            ..Header::default()
        };
        settle_result(&mut row, &header, None);
        row
    };
    let mut row = read(AgentHistoryItemId::new(6));
    let mut call = TrajectoryRow::new(
        TrajectoryKey { ordinal: 9, ..key },
        None,
        RowKind::Tool,
        "exec_command",
    );
    call.call_id = row.call_id.clone();
    assert!(call.attach_result(&mut row));
    assert_eq!(call.historical_timing, Some(HistoricalTiming::Command));
    assert_eq!((call.started_ms, call.elapsed_ms), (None, Some(101)));
    assert_eq!(call.terminal_exit_code, Some(0));

    let observed = read(item_id);
    assert_eq!(observed.historical_timing, Some(HistoricalTiming::Activity));
    assert_eq!(
        (observed.started_ms, observed.elapsed_ms),
        (Some(5), Some(120))
    );
    assert!(observed.tool.is_none());
}
