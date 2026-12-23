//! The merged stream updates: the rows they keep, and the one place a
//! merge stops.

use std::sync::Arc;

use ratatui::text::Line;

use super::Incoming;
use crate::history_cell::{HistoryCell, LiveCell, StreamId, StreamTailCell};
use crate::streaming::controller::{StreamUpdate, TailRows};

#[derive(Debug)]
struct Row(&'static str);

impl HistoryCell for Row {
    fn display_lines(&self, _width: u16) -> Vec<Line<'static>> {
        vec![Line::from(self.0)]
    }

    fn raw_lines(&self) -> Vec<Line<'static>> {
        self.display_lines(80)
    }
}

fn tail() -> Arc<LiveCell<StreamTailCell>> {
    LiveCell::new(StreamTailCell::new(StreamId::next()))
}

fn update(tail: &Arc<LiveCell<StreamTailCell>>, rows: &[&'static str]) -> StreamUpdate {
    StreamUpdate {
        tail: Arc::clone(tail),
        committed: rows.iter().map(|row| Box::new(Row(row)) as _).collect(),
        shown: None,
        ended: false,
    }
}

fn rows(update: &StreamUpdate) -> Vec<String> {
    update
        .committed
        .iter()
        .map(|cell| cell.display_lines(80)[0].spans[0].content.to_string())
        .collect()
}

#[test]
fn consecutive_updates_of_one_stream_merge_and_keep_every_row_in_order() {
    let tail = tail();
    let mut pending = Incoming::default();

    pending.push(update(&tail, &["a"]));
    pending.push(update(&tail, &["b", "c"]));
    pending.push(update(&tail, &["d"]));

    assert_eq!(pending.len(), 1, "one pending update for one stream");
    let merged = pending.at(0).expect("the pending update");
    assert_eq!(rows(merged), ["a", "b", "c", "d"]);
}

#[test]
fn merging_keeps_only_the_newest_shown_and_the_end() {
    let tail = tail();
    let mut pending = Incoming::default();

    let mut first = update(&tail, &["a"]);
    first.shown = Some(TailRows(Some(Box::new(Row("first")))));
    let mut second = update(&tail, &["b"]);
    second.shown = Some(TailRows(Some(Box::new(Row("second")))));
    let mut last = update(&tail, &["c"]);
    last.shown = Some(TailRows(None));
    last.ended = true;

    pending.push(first);
    pending.push(second);
    pending.push(last);

    let merged = pending.at(0).expect("the pending update");
    let rows_shown = merged.shown.as_ref().expect("shown");
    assert!(
        rows_shown.0.is_none(),
        "the newest update's tail is the one applied"
    );
    assert!(merged.ended);
    assert_eq!(rows(merged), ["a", "b", "c"]);
}

#[test]
fn taking_what_is_pending_applies_the_rows_in_the_order_they_arrived() {
    let tail = tail();
    let mut pending = Incoming::default();

    pending.push(update(&tail, &["a"]));
    pending.push(update(&tail, &["b"]));
    pending.push(update(&tail, &["c"]));

    let taken: Vec<_> = pending.take().collect();
    assert_eq!(taken.len(), 1, "one pending update for one stream");
    assert_eq!(rows(&taken[0]), ["a", "b", "c"]);
    assert_eq!(pending.len(), 0, "what was taken is cleared");
}

#[test]
fn updates_of_two_streams_stay_separate() {
    let answer = tail();
    let plan = tail();
    let mut pending = Incoming::default();

    pending.push(update(&answer, &["a"]));
    pending.push(update(&plan, &["p"]));
    pending.push(update(&answer, &["b"]));

    assert_eq!(pending.len(), 2);
    assert_eq!(rows(pending.at(0).expect("the answer")), ["a", "b"]);
    assert_eq!(rows(pending.at(1).expect("the plan")), ["p"]);
}

#[test]
fn taking_the_pending_updates_lets_the_next_run_merge_again() {
    let tail = tail();
    let mut pending = Incoming::default();

    pending.push(update(&tail, &["a"]));
    assert_eq!(pending.take().count(), 1);
    assert!(pending.len() == 0, "taking applies and clears what it took");

    pending.push(update(&tail, &["b"]));
    pending.push(update(&tail, &["c"]));
    assert_eq!(rows(pending.at(0).expect("the pending update")), ["b", "c"]);
}
