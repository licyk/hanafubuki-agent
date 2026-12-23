//! The tail as the view paints it: from its first row, its last rows under
//! a header when it is taller, and the controls reached by a click and F4
//! without it ever scrolling.

use crate::transcript_view::tests::fixtures::mouse;
use ratatui::crossterm::event::{KeyCode, MouseButton, MouseEventKind};

use super::*;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use crate::render::highlight::{current_syntax_theme, resolve_theme_by_name, set_syntax_theme};
use crate::transcript_view::tests::fixtures::{cell, key, live, text, tool_call};

fn paint(
    view: &mut TranscriptView,
    cells: &[Arc<dyn HistoryCell>],
    width: u16,
    height: u16,
    separated: bool,
) -> String {
    let entries = view.measure_tail(cells, width, separated);
    let area = Rect::new(0, 0, width, height);
    let mut buffer = Buffer::empty(area);
    view.render_tail(area, &mut buffer, cells, &entries);
    text(&buffer)
}

#[test]
fn the_tail_is_painted_from_its_first_row_separated_from_what_was_written() {
    let mut view = TranscriptView::default();
    let cells = [cell("first"), cell("second")];
    assert_eq!(
        paint(&mut view, &cells, 20, 5, false),
        "first\n\nsecond\n\n"
    );
    assert_eq!(paint(&mut view, &cells, 20, 5, true), "\nfirst\n\nsecond\n");
}

#[test]
fn a_tail_taller_than_its_area_shows_its_last_rows_under_their_entrys_header() {
    let mut view = TranscriptView::default();
    let running = live("Thinking\nline 1\nline 2\nline 3\nline 4\nline 5");
    let cells: [Arc<dyn HistoryCell>; 1] = [running];
    assert_eq!(
        paint(&mut view, &cells, 20, 3, false),
        "Thinking\nline 4\nline 5"
    );
}

#[test]
fn a_click_on_a_control_toggles_it_and_the_tail_stays_at_its_latest_rows() {
    let mut view = TranscriptView::default();
    let mut cells = vec![tool_call("call-1", 20)];
    let screen = paint(&mut view, &cells, 40, 30, false);
    assert!(!screen.contains("out 10"), "{screen}");
    let row = screen
        .lines()
        .position(|line| line.contains("+ 17 lines"))
        .expect(&screen);
    let column = screen.lines().nth(row).unwrap().find('+').unwrap();
    let point = |kind| mouse(kind, column as u16, row as u16);
    assert!(!view.tail_mouse(&cells, point(MouseEventKind::Down(MouseButton::Left))));
    assert!(!view.tail_mouse(&cells, point(MouseEventKind::Drag(MouseButton::Left))));
    assert!(!view.tail_mouse(&cells, point(MouseEventKind::Up(MouseButton::Left))));
    assert!(!view.tail_mouse(&cells, point(MouseEventKind::Down(MouseButton::Left))));
    assert!(view.tail_mouse(&cells, point(MouseEventKind::Up(MouseButton::Left))));
    let screen = paint(&mut view, &cells, 40, 30, false);
    assert!(screen.contains("out 10"), "{screen}");
    assert!(screen.contains("− Show less"), "{screen}");

    // An entry added after the toggle shows, as the newest row.
    cells.push(cell("after the toggle"));
    let screen = paint(&mut view, &cells, 40, 8, false);
    assert!(screen.trim_end().ends_with("after the toggle"), "{screen}");
    // A click elsewhere toggles nothing.
    assert!(!view.tail_mouse(&cells, mouse(MouseEventKind::Down(MouseButton::Left), 0, 7)));
}

#[test]
fn f4_focuses_the_tails_activity_and_enter_expands_it_in_place() {
    let mut view = TranscriptView::default();
    let cells = vec![cell("note"), tool_call("call-1", 20)];
    paint(&mut view, &cells, 40, 30, false);
    assert!(view.handle_tail_key(key(KeyCode::F(4)), &cells).is_some());
    assert!(view.handle_tail_key(key(KeyCode::Enter), &cells).is_some());
    let screen = paint(&mut view, &cells, 40, 30, false);
    assert!(screen.starts_with("note"), "{screen}");
    assert!(screen.contains("out 10"), "{screen}");
    // Typing goes back to the composer.
    assert!(view
        .handle_tail_key(key(KeyCode::Char('a')), &cells)
        .is_none());
}

#[test]
fn a_click_on_a_header_toggles_its_entry_in_the_tail() {
    let mut view = TranscriptView::default();
    let cells = vec![cell("note"), tool_call("call-1", 20)];
    let screen = paint(&mut view, &cells, 40, 30, false);
    let row = screen
        .lines()
        .position(|line| line.contains("Called shell"))
        .expect(&screen);
    let row = u16::try_from(row).unwrap();
    // The press waits for its release, which must be on the same cell.
    assert!(!view.tail_mouse(
        &cells,
        mouse(MouseEventKind::Down(MouseButton::Left), 4, row)
    ));
    assert!(!view.tail_mouse(&cells, mouse(MouseEventKind::Up(MouseButton::Left), 5, row)));
    assert!(!paint(&mut view, &cells, 40, 30, false).contains("out 10"));
    assert!(!view.tail_mouse(
        &cells,
        mouse(MouseEventKind::Down(MouseButton::Left), 4, row)
    ));
    assert!(view.tail_mouse(&cells, mouse(MouseEventKind::Up(MouseButton::Left), 4, row)));
    let screen = paint(&mut view, &cells, 40, 30, false);
    assert!(screen.contains("out 10"), "{screen}");
    // A release with no press toggles nothing.
    assert!(!view.tail_mouse(&cells, mouse(MouseEventKind::Up(MouseButton::Left), 4, row)));
}

#[derive(Debug)]
struct CountingCell {
    text: String,
    renders: Arc<AtomicUsize>,
    revision: AtomicU64,
    tick: Option<Arc<AtomicU64>>,
}

impl CountingCell {
    fn new(text: &str) -> Arc<Self> {
        Arc::new(Self {
            text: text.to_owned(),
            renders: Arc::default(),
            revision: AtomicU64::new(0),
            tick: None,
        })
    }
}

impl HistoryCell for CountingCell {
    fn display_lines(&self, _width: u16) -> Vec<Line<'static>> {
        self.renders.fetch_add(1, Ordering::Relaxed);
        self.text
            .lines()
            .map(|line| line.to_owned().into())
            .collect()
    }

    fn raw_lines(&self) -> Vec<Line<'static>> {
        self.display_lines(80)
    }

    fn revision(&self) -> u64 {
        self.revision.load(Ordering::Relaxed)
    }

    fn transcript_animation_tick(&self) -> Option<u64> {
        self.tick.as_ref().map(|tick| tick.load(Ordering::Relaxed))
    }
}

#[test]
fn measuring_again_without_a_change_does_not_layout_any_cell() {
    let cells: Vec<Arc<dyn HistoryCell>> = (0..64)
        .map(|index| CountingCell::new(&format!("history {index}")) as Arc<dyn HistoryCell>)
        .collect();
    let mut view = TranscriptView::default();
    view.measure_tail(&cells, 40, false);
    let renders: Vec<usize> = cells
        .iter()
        .map(|cell| {
            cell.as_any()
                .downcast_ref::<CountingCell>()
                .unwrap()
                .renders
                .load(Ordering::Relaxed)
        })
        .collect();
    assert_eq!(renders, vec![1; cells.len()]);
    for _ in 0..5 {
        view.measure_tail(&cells, 40, false);
    }
    for (cell, before) in cells.iter().zip(renders) {
        assert_eq!(
            cell.as_any()
                .downcast_ref::<CountingCell>()
                .unwrap()
                .renders
                .load(Ordering::Relaxed),
            before,
            "a repeated measurement must not lay the cell out again"
        );
    }
}

#[test]
fn changing_one_cells_revision_lays_out_only_that_cell() {
    let cells: Vec<Arc<dyn HistoryCell>> = (0..32)
        .map(|index| CountingCell::new(&format!("history {index}")) as Arc<dyn HistoryCell>)
        .collect();
    let mut view = TranscriptView::default();
    view.measure_tail(&cells, 40, false);
    let count = |cell: &Arc<dyn HistoryCell>| {
        cell.as_any()
            .downcast_ref::<CountingCell>()
            .unwrap()
            .renders
            .load(Ordering::Relaxed)
    };
    cells[5]
        .as_any()
        .downcast_ref::<CountingCell>()
        .unwrap()
        .revision
        .store(1, Ordering::Relaxed);
    view.measure_tail(&cells, 40, false);
    assert_eq!(count(&cells[5]), 2);
    for (index, cell) in cells.iter().enumerate() {
        if index != 5 {
            assert_eq!(count(cell), 1, "cell {index} stayed unchanged");
        }
    }
}

#[test]
fn width_theme_and_presentation_changes_invalidate_the_measurement_cache() {
    let previous_theme = current_syntax_theme();
    let cells: Vec<Arc<dyn HistoryCell>> = (0..8)
        .map(|index| CountingCell::new(&format!("history {index}")) as Arc<dyn HistoryCell>)
        .collect();
    let count = |cell: &Arc<dyn HistoryCell>| {
        cell.as_any()
            .downcast_ref::<CountingCell>()
            .unwrap()
            .renders
            .load(Ordering::Relaxed)
    };
    let mut view = TranscriptView::default();
    view.measure_tail(&cells, 40, false);
    view.measure_tail(&cells, 40, false);
    assert_eq!(count(&cells[0]), 1);

    view.measure_tail(&cells, 20, false);
    assert_eq!(count(&cells[0]), 2, "width change");

    set_syntax_theme(resolve_theme_by_name("base16-ocean-dark", None).unwrap());
    view.measure_tail(&cells, 20, false);
    assert_eq!(count(&cells[0]), 3, "theme change");
    set_syntax_theme(previous_theme);

    view.set_presentation(true, HistoryRenderMode::Raw);
    view.measure_tail(&cells, 20, false);
    assert_eq!(count(&cells[0]), 4, "presentation change");
}

#[test]
fn animation_tick_refreshes_the_measurement_on_a_later_frame() {
    let tick = Arc::new(AtomicU64::new(0));
    let cell = Arc::new(CountingCell {
        text: "running".to_owned(),
        renders: Arc::default(),
        revision: AtomicU64::new(0),
        tick: Some(Arc::clone(&tick)),
    });
    let cells: Vec<Arc<dyn HistoryCell>> = vec![cell.clone()];
    let mut view = TranscriptView::default();
    view.measure_tail(&cells, 40, false);
    assert_eq!(cell.renders.load(Ordering::Relaxed), 1);
    tick.store(1, Ordering::Relaxed);
    view.measure_tail(&cells, 40, false);
    assert_eq!(cell.renders.load(Ordering::Relaxed), 2);
    tick.store(2, Ordering::Relaxed);
    view.measure_tail(&cells, 40, false);
    assert_eq!(cell.renders.load(Ordering::Relaxed), 3);
}

#[test]
fn tail_entries_stay_aligned_when_cells_are_inserted_or_reordered() {
    let first = CountingCell::new("first");
    let tool = tool_call("call-1", 20);
    let mut cells = vec![Arc::clone(&first) as Arc<dyn HistoryCell>, tool.clone()];
    let mut view = TranscriptView::default();
    view.measure_tail(&cells, 40, false);
    let entries = view.measure_tail(&cells, 40, false);
    assert_eq!(entries.len(), 2);
    assert_eq!(first.renders.load(Ordering::Relaxed), 1);
    // Appending a cell measures only the new one.
    let appended = CountingCell::new("appended");
    cells.push(Arc::clone(&appended) as Arc<dyn HistoryCell>);
    let entries = view.measure_tail(&cells, 40, false);
    assert_eq!(entries.len(), 3);
    assert_eq!(first.renders.load(Ordering::Relaxed), 1);
    assert_eq!(appended.renders.load(Ordering::Relaxed), 1);
    // Removing what was written leaves the remaining cell's measurement intact.
    let trimmed = cells[1..].to_vec();
    let entries = view.measure_tail(&trimmed, 40, false);
    assert_eq!(entries.len(), 2);
    assert!(entries[0].control);
    assert_eq!(appended.renders.load(Ordering::Relaxed), 1);
}

#[test]
fn render_tail_paints_from_measured_entries() {
    let renders = Arc::new(AtomicUsize::new(0));
    let cells: Vec<Arc<dyn HistoryCell>> = (0..32)
        .map(|index| {
            Arc::new(crate::transcript_view::tests::fixtures::TestCell {
                text: format!("history {index}"),
                renders: Arc::clone(&renders),
            }) as Arc<dyn HistoryCell>
        })
        .collect();
    let mut view = TranscriptView::default();
    let entries = view.measure_tail(&cells, 40, false);
    let measured = renders.load(Ordering::Relaxed);
    let area = Rect::new(0, 0, 40, 8);
    let mut buffer = Buffer::empty(area);
    view.render_tail(area, &mut buffer, &cells, &entries);
    let painted = renders.load(Ordering::Relaxed);
    assert_eq!(
        painted, measured,
        "render_tail must reuse measured entries without laying out again"
    );
    assert!(text(&buffer).contains("history 31"));
}
