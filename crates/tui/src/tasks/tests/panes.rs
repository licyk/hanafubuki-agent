use super::*;
use crate::split_pane::Resize;
use ratatui::crossterm::event::{MouseButton, MouseEventKind};

#[test]
fn resizing_prefers_the_chosen_columns_across_sections_and_narrow_layouts() {
    let mut tasks = fixture();
    screen_at(&mut tasks, 76, 20);
    assert!(!tasks.can_resize());
    screen_at(&mut tasks, 77, 20);
    assert!(tasks.can_resize());
    screen_at(&mut tasks, 78, 20);
    assert!(tasks.can_resize());
    screen(&mut tasks);
    let divider = tasks.divider.region().unwrap();
    let from = Rect {
        x: divider.x + 2,
        ..divider
    };
    tasks.mouse(pointer(MouseEventKind::Down(MouseButton::Left), from));
    tasks.mouse(pointer(MouseEventKind::Drag(MouseButton::Left), from));
    screen(&mut tasks);
    assert_eq!(tasks.divider.region(), Some(divider));
    let to = Rect {
        x: from.x + 9,
        ..from
    };
    assert!(tasks
        .mouse(pointer(MouseEventKind::Up(MouseButton::Left), to))
        .is_none());
    assert!(!tasks.divider.dragging());
    screen(&mut tasks);
    assert_eq!(tasks.divider.region().unwrap().x, divider.x + 9);
    press(&mut tasks, KeyCode::Right);
    screen_at(&mut tasks, 50, 16);
    assert!(!tasks.divider.adjust(Resize::Left));
    screen(&mut tasks);
    assert_eq!(tasks.divider.region().unwrap().x, divider.x + 9);
    tasks.divider.adjust(Resize::Equal);
    screen(&mut tasks);
    assert!(tasks.screen.list.width.abs_diff(tasks.screen.details.width) <= 1);
    tasks.mouse(pointer(
        MouseEventKind::Down(MouseButton::Left),
        tasks.divider.region().unwrap(),
    ));
    press(&mut tasks, KeyCode::Char('?'));
    let help = screen(&mut tasks);
    assert!(!tasks.can_resize() && !tasks.divider.dragging());
    assert!(help.contains("Divider left"), "{help}");
    press(&mut tasks, KeyCode::Esc);
    screen(&mut tasks);
    assert!(tasks.can_resize());
    press(&mut tasks, KeyCode::Char('x'));
    screen(&mut tasks);
    assert!(!tasks.can_resize());
}

#[test]
fn a_reordered_task_and_a_dragged_button_are_not_clicks() {
    let mut tasks = fixture();
    screen(&mut tasks);
    let row = |tasks: &Tasks, i| {
        tasks
            .screen
            .hits
            .iter()
            .find(|(_, t)| *t == Target::Row(i))
            .unwrap()
            .0
    };
    let second = row(&tasks, 1);
    tasks.mouse(pointer(MouseEventKind::Down(MouseButton::Left), second));
    let mut view = tasks.view.clone().unwrap();
    view.tasks.agents.swap(0, 1);
    tasks.ingest(Ok(view));
    screen(&mut tasks);
    let first = row(&tasks, 0);
    assert!(tasks
        .mouse(pointer(MouseEventKind::Up(MouseButton::Left), first))
        .is_none());
    assert_eq!(tasks.selected(), 1);
    let open = tasks
        .screen
        .hits
        .iter()
        .find(|(_, t)| *t == Target::Primary)
        .unwrap()
        .0;
    tasks.mouse(pointer(MouseEventKind::Down(MouseButton::Left), open));
    tasks.mouse(pointer(MouseEventKind::Drag(MouseButton::Left), first));
    assert!(tasks
        .mouse(pointer(MouseEventKind::Up(MouseButton::Left), open))
        .is_none());
    assert_eq!(tasks.selected(), 1);
    let mut view = tasks.view.clone().unwrap();
    screen_at(&mut tasks, 32, 12);
    press(&mut tasks, KeyCode::Enter);
    assert!(tasks.in_details);
    view.tasks.agents.clear();
    tasks.ingest(Ok(view));
    screen(&mut tasks);
    assert!(!tasks.in_details && !tasks.divider.visible());
}
