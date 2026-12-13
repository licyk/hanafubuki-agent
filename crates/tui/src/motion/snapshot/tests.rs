//! The picture a closing pane leaves behind: taken from where it stood, and
//! drawn narrowed as it slides out.

use super::*;
use ratatui::text::Line;
use ratatui::widgets::Widget;

fn drawn(text: &str) -> Buffer {
    let mut buffer = Buffer::empty(Rect::new(0, 0, 12, 3));
    for (row, line) in text.lines().enumerate() {
        ratatui::widgets::Paragraph::new(Line::from(line))
            .render(Rect::new(0, row as u16, 12, 1), &mut buffer);
    }
    buffer
}

#[test]
fn a_snapshot_keeps_the_pane_as_it_stood() {
    let buffer = drawn("side pane\nsecond row\nthird row");
    let snapshot = PaneSnapshot::take(Rect::new(0, 0, 12, 3), &buffer);
    assert_eq!(snapshot.area(), Rect::new(0, 0, 12, 3));
}

#[test]
fn a_narrowed_pane_shows_what_fits_of_it() {
    let buffer = drawn("side pane\nsecond row\nthird row");
    let snapshot = PaneSnapshot::take(Rect::new(0, 0, 12, 3), &buffer);
    let mut target = Buffer::empty(Rect::new(0, 0, 10, 3));
    snapshot.paint(Rect::new(0, 0, 5, 3), &mut target);
    let text = |buffer: &Buffer, y: u16| {
        (0..5)
            .map(|x| buffer[(x, y)].symbol().to_string())
            .collect::<String>()
    };
    assert_eq!(text(&target, 0), "side ");
    assert_eq!(text(&target, 1), "secon");
}

#[test]
fn a_pane_that_never_drew_paints_nothing() {
    let snapshot = PaneSnapshot::take(Rect::new(0, 0, 0, 0), &Buffer::empty(Rect::new(0, 0, 4, 2)));
    let mut target = Buffer::empty(Rect::new(0, 0, 4, 2));
    snapshot.paint(Rect::new(0, 0, 4, 2), &mut target);
    assert_eq!(target, Buffer::empty(Rect::new(0, 0, 4, 2)));
}

#[test]
fn the_pane_is_drawn_where_it_now_is() {
    let buffer = drawn("side pane\nsecond row\nthird row");
    let snapshot = PaneSnapshot::take(Rect::new(0, 0, 12, 3), &buffer);
    let mut target = Buffer::empty(Rect::new(0, 0, 12, 3));
    snapshot.paint(Rect::new(6, 0, 6, 3), &mut target);
    assert_eq!(target[(6, 0)].symbol(), "s");
    assert_eq!(target[(0, 0)].symbol(), " ");
}

#[test]
fn a_slide_never_leaves_half_a_wide_character_in_the_next_pane() {
    let snapshot = PaneSnapshot::take(Rect::new(0, 0, 12, 1), &drawn("a中文"));
    let mut buf = drawn("    neighbor");
    snapshot.paint(Rect::new(2, 0, 2, 1), &mut buf);
    assert_eq!(buf[(2, 0)].symbol(), "a");
    assert_eq!(buf[(3, 0)].symbol(), " ");
    assert_eq!(buf[(4, 0)].symbol(), "n");
}

#[test]
fn sliding_content_uses_stable_columns_while_only_visible_cells_and_hits_cross_the_edge() {
    let mut buf = drawn("xyz neighbor");
    let viewport = Viewport::new(Rect::new(1, 0, 2, 1), 17);
    let mut hits = viewport.paint(&mut buf, |area, pane| {
        assert_eq!(area.width, 17);
        Line::from("a中文").render(area, pane);
        vec![Rect::new(1, 0, 3, 1), Rect::new(4, 0, 2, 1)]
    });
    viewport.clip_hits(&mut hits);
    assert_eq!(hits, vec![viewport.visible]);
    assert_eq!(buf[(0, 0)].symbol(), "x");
    assert_eq!(buf[(1, 0)].symbol(), "a");
    assert_eq!(buf[(2, 0)].symbol(), " ");
    assert_eq!(buf[(4, 0)].symbol(), "n");
}
