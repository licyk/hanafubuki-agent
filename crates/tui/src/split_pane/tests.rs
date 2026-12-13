// Modified from OpenAI Codex 57a808a392 (Apache-2.0).

use super::*;

fn at(column: u16, kind: MouseEventKind) -> MouseEvent {
    MouseEvent {
        column,
        row: 4,
        kind,
        modifiers: ratatui::crossterm::event::KeyModifiers::NONE,
    }
}

#[test]
fn a_nested_split_grabs_without_a_jump_and_keeps_the_chosen_share() {
    let mut pane = Divider::default();
    let area = Rect::new(13, 3, 150, 18);
    for edge in [Edge::Left, Edge::Right] {
        let whole = pane.split(area, edge, 60, 24, 36, 2);
        pane.bind(Some(whole));
        let x = whole.divider.x + 1;
        assert!(pane.mouse(at(x, MouseEventKind::Down(MouseButton::Left))));
        assert!(pane.mouse(at(x, MouseEventKind::Drag(MouseButton::Left))));
        assert_eq!(pane.split(area, edge, 60, 24, 36, 2), whole);
        assert!(pane.mouse(at(x + 9, MouseEventKind::Up(MouseButton::Left))));
        assert!(!pane.dragging());
        assert!(!pane.mouse(at(x + 10, MouseEventKind::Drag(MouseButton::Left))));
        let resized = pane.split(area, edge, 60, 24, 36, 2);
        assert_eq!(resized.divider.x, whole.divider.x + 9);
        assert_eq!(
            pane.split(Rect { width: 300, ..area }, edge, 60, 24, 36, 2)
                .width(),
            resized.width() * 2
        );
        pane.bind(None);
        assert!(!pane.adjust(Resize::Equal));
        assert_eq!(pane.split(area, edge, 60, 24, 36, 2), resized);
        pane.bind(Some(resized));
        for change in [Resize::Left, Resize::Left, Resize::Right] {
            assert!(pane.adjust(change));
        }
        assert_eq!(
            pane.split(area, edge, 60, 24, 36, 2).divider.x,
            resized.divider.x - 4
        );
        pane.adjust(Resize::Equal);
        let equal = pane.split(area, edge, 60, 24, 36, 2);
        assert_eq!(equal.left.width, equal.right.width);
        pane = Divider::default();
    }
}

#[test]
fn releasing_a_drag_outside_clamps_and_hiding_the_track_cancels() {
    let mut pane = Divider::default();
    let area = Rect::new(17, 1, 120, 9);
    let split = pane.split(area, Edge::Right, 40, 36, 64, 1);
    pane.bind(Some(split));
    pane.mouse(at(split.divider.x, MouseEventKind::Down(MouseButton::Left)));
    pane.mouse(at(0, MouseEventKind::Drag(MouseButton::Left)));
    assert_eq!(pane.split(area, Edge::Right, 40, 36, 64, 1).left.width, 64);
    pane.mouse(at(u16::MAX, MouseEventKind::Drag(MouseButton::Left)));
    assert_eq!(pane.split(area, Edge::Right, 40, 36, 64, 1).right.width, 36);
    pane.bind(None);
    assert!(!pane.dragging());
    assert!(!pane.mouse(at(0, MouseEventKind::Up(MouseButton::Left))));
}
