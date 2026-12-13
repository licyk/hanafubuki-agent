use super::*;
use ratatui::crossterm::event::KeyModifiers;

#[test]
fn only_one_release_on_the_same_logical_control_activates() {
    let mut press = Press::default();
    let first = Rect::new(13, 5, 7, 1);
    let second = Rect::new(13, 6, 7, 1);
    let hits = [(first, 9), (second, 2)];
    let event = |kind, row| MouseEvent {
        kind,
        column: 16,
        row,
        modifiers: KeyModifiers::NONE,
    };
    let down = event(MouseEventKind::Down(MouseButton::Left), 5);
    let up = event(MouseEventKind::Up(MouseButton::Left), 5);
    assert_eq!(press.click(down, &hits), None);
    assert_eq!(press.click(up, &[(first, 2), (second, 9)]), None);
    press.click(down, &hits);
    assert_eq!(press.click(MouseEvent { row: 6, ..up }, &hits), None);
    press.click(down, &hits);
    press.click(event(MouseEventKind::Drag(MouseButton::Left), 7), &hits);
    assert_eq!(press.click(up, &hits), None);
    press.click(down, &hits);
    press.cancel();
    assert_eq!(press.click(up, &hits), None);
    press.click(down, &hits);
    assert_eq!(press.click(up, &hits), Some(9));
    assert_eq!(press.click(up, &hits), None);
}
